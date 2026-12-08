// node:wasi — Sandboxed WASI Preview 1 (wasi_snapshot_preview1) over Offscript's
// WebAssembly, virtual node:fs (strictly jailed to preopens), node:crypto, and process.
import * as fs from 'node:fs';
import { randomFillSync } from 'node:crypto';

const core = __es.node_core;
const proc = core.process;
const { makeNodeError, ERR_INVALID_ARG_TYPE, ERR_INVALID_ARG_VALUE } = core.errors;
const U8 = Uint8Array;

const encoder = new TextEncoder();
const decoder = new TextDecoder();

// WASI Preview 1 errno constants.
const ESUCCESS = 0;
const EACCES = 2;
const EBADF = 8;
const EEXIST = 20;
const EINVAL = 28;
const EIO = 29;
const EISDIR = 31;
const ENOENT = 44;
const ENOSYS = 52;
const ENOTDIR = 54;
const ENOTEMPTY = 55;
const ENOTSUP = 58;
const EPERM = 63;
const EROFS = 69;
const ESPIPE = 70;
const ENOTCAPABLE = 76;

// WASI Preview 1 file types.
const FILETYPE_UNKNOWN = 0;
const FILETYPE_CHARACTER_DEVICE = 2;
const FILETYPE_DIRECTORY = 3;
const FILETYPE_REGULAR_FILE = 4;
const FILETYPE_SYMBOLIC_LINK = 7;

// WASI Preview 1 open flags (`oflags`).
const OFLAGS_CREAT = 1;
const OFLAGS_DIRECTORY = 2;
const OFLAGS_EXCL = 4;
const OFLAGS_TRUNC = 8;

// WASI Preview 1 fd flags (`fdflags`).
const FDFLAGS_APPEND = 1;

// WASI Preview 1 rights (broad sandboxed rights within preopened directories).
const RIGHTS_ALL_FILE = 0x1fffffffn;
const RIGHTS_ALL_DIR = 0x1fffffffn;
const RIGHTS_STDIO = 0x42n; // FD_READ | FD_WRITE

const MAX_WASI_FDS = 1024;
const MAX_WASI_FILE_BYTES = 64 * 1024 * 1024;

class WasiExit {
  constructor(code) {
    this.code = code >>> 0;
  }
}

function mapFsError(err) {
  const code = err && err.code;
  switch (code) {
    case 'ENOENT': return ENOENT;
    case 'EACCES': return EACCES;
    case 'EPERM': return EPERM;
    case 'EEXIST': return EEXIST;
    case 'EISDIR': return EISDIR;
    case 'ENOTDIR': return ENOTDIR;
    case 'ENOTEMPTY': return ENOTEMPTY;
    case 'EINVAL': return EINVAL;
    case 'EROFS': return EROFS;
    case 'ENOTSUP': return ENOTSUP;
    default: return EIO;
  }
}

function normalizePosixRoot(raw) {
  if (typeof raw !== 'string' || raw.length === 0) return '/';
  const parts = [];
  const segs = raw.split('/');
  for (let i = 0; i < segs.length; i++) {
    const s = segs[i];
    if (s === '' || s === '.') continue;
    if (s === '..') {
      if (parts.length > 0) parts.pop();
    } else {
      parts.push(s);
    }
  }
  return '/' + parts.join('/');
}

// Resolve `relPath` strictly inside `dirEntry.root` (preopen jail).
// Returns `{ ok: true, path }` or `{ ok: false, errno }`.
function resolveJailedPath(dirEntry, relPath) {
  if (typeof relPath !== 'string' || relPath.indexOf('\0') >= 0) {
    return { ok: false, errno: EINVAL };
  }
  if (relPath.startsWith('/')) {
    return { ok: false, errno: ENOTCAPABLE };
  }
  const rootParts = dirEntry.root === '/' ? [] : dirEntry.root.slice(1).split('/');
  const curParts = dirEntry.path === '/' ? [] : dirEntry.path.slice(1).split('/');
  const segs = relPath.split('/');
  for (let i = 0; i < segs.length; i++) {
    const seg = segs[i];
    if (seg === '' || seg === '.') continue;
    if (seg === '..') {
      if (curParts.length <= rootParts.length) {
        return { ok: false, errno: ENOTCAPABLE };
      }
      curParts.pop();
    } else {
      curParts.push(seg);
    }
  }
  // Double-check root prefix invariant.
  for (let i = 0; i < rootParts.length; i++) {
    if (curParts[i] !== rootParts[i]) {
      return { ok: false, errno: ENOTCAPABLE };
    }
  }
  return { ok: true, path: '/' + curParts.join('/') };
}

function writeFilestat(dv, ptr, filetype, size, atimeNs, mtimeNs, ctimeNs, ino) {
  dv.setBigUint64(ptr, 0n, true);             // dev
  dv.setBigUint64(ptr + 8, ino, true);        // ino
  dv.setUint8(ptr + 16, filetype);            // filetype
  dv.setUint8(ptr + 17, 0);
  dv.setUint16(ptr + 18, 0, true);
  dv.setUint32(ptr + 20, 0, true);
  dv.setBigUint64(ptr + 24, 1n, true);        // nlink
  dv.setBigUint64(ptr + 32, size, true);      // size
  dv.setBigUint64(ptr + 40, atimeNs, true);   // atim
  dv.setBigUint64(ptr + 48, mtimeNs, true);   // mtim
  dv.setBigUint64(ptr + 56, ctimeNs, true);   // ctim
}

function statToFiletype(st) {
  if (st.isDirectory()) return FILETYPE_DIRECTORY;
  if (st.isSymbolicLink()) return FILETYPE_SYMBOLIC_LINK;
  if (st.isFile()) return FILETYPE_REGULAR_FILE;
  return FILETYPE_UNKNOWN;
}

function msToNsBigInt(ms) {
  if (!Number.isFinite(ms) || ms <= 0) return 0n;
  return BigInt(Math.trunc(ms)) * 1_000_000n;
}

function hashPathIno(p) {
  let h = 2166136261;
  for (let i = 0; i < p.length; i++) {
    h ^= p.charCodeAt(i);
    h = Math.imul(h, 16777619) >>> 0;
  }
  return BigInt(h || 1);
}

class WASI {
  constructor(options) {
    if (options === null || typeof options !== 'object') {
      throw ERR_INVALID_ARG_TYPE('options.version', 'string', undefined);
    }
    const version = options.version;
    if (typeof version !== 'string') {
      throw ERR_INVALID_ARG_TYPE('options.version', 'string', version);
    }
    if (version !== 'preview1' && version !== 'unstable') {
      throw ERR_INVALID_ARG_VALUE('options.version', version, "must be 'preview1' or 'unstable'");
    }
    if (options.args !== undefined && !Array.isArray(options.args)) {
      throw ERR_INVALID_ARG_TYPE('options.args', 'Array', options.args);
    }
    if (options.env !== undefined && (typeof options.env !== 'object' || options.env === null)) {
      throw ERR_INVALID_ARG_TYPE('options.env', 'Object', options.env);
    }
    if (options.preopens !== undefined && (typeof options.preopens !== 'object' || options.preopens === null)) {
      throw ERR_INVALID_ARG_TYPE('options.preopens', 'Object', options.preopens);
    }

    this._version = version;
    this._returnOnExit = options.returnOnExit !== undefined ? Boolean(options.returnOnExit) : true;
    this._args = (options.args || []).map((a) => encoder.encode(String(a)));
    const envObj = options.env || {};
    this._env = [];
    const envKeys = Object.keys(envObj);
    for (let i = 0; i < envKeys.length; i++) {
      const k = envKeys[i];
      const v = envObj[k];
      if (v !== undefined) {
        this._env.push(encoder.encode(k + '=' + String(v)));
      }
    }

    this._memory = null;
    this._started = false;
    this._fds = new Map();
    this._fds.set(0, { kind: 'stdio', fd: 0 });
    this._fds.set(1, { kind: 'stdio', fd: 1 });
    this._fds.set(2, { kind: 'stdio', fd: 2 });
    this._nextFd = 3;

    const preopens = options.preopens || {};
    const preKeys = Object.keys(preopens);
    for (let i = 0; i < preKeys.length; i++) {
      const guestName = preKeys[i];
      const hostPath = normalizePosixRoot(String(preopens[guestName]));
      const fd = this._allocFd();
      this._fds.set(fd, {
        kind: 'dir',
        path: hostPath,
        root: hostPath,
        preopenName: guestName,
        preopenBytes: encoder.encode(guestName),
      });
    }

    this.wasiImport = this._buildImports();
  }

  _allocFd() {
    while (this._fds.has(this._nextFd)) {
      this._nextFd += 1;
    }
    const fd = this._nextFd;
    this._nextFd += 1;
    return fd;
  }

  _view() {
    if (this._memory === null) {
      throw makeNodeError(Error, 'ERR_WASI_NOT_STARTED', 'WASI instance memory is not bound');
    }
    const buf = this._memory.buffer;
    return { u8: new U8(buf), dv: new DataView(buf) };
  }

  _readString(ptr, len) {
    const { u8 } = this._view();
    return decoder.decode(u8.subarray(ptr >>> 0, (ptr >>> 0) + (len >>> 0)));
  }

  _flushFile(entry) {
    if (entry.kind === 'file' && entry.dirty) {
      fs.writeFileSync(entry.path, entry.buf);
      entry.dirty = false;
    }
  }

  _buildImports() {
    const self = this;

    return {
      args_sizes_get(argcPtr, argvBufSizePtr) {
        const { dv } = self._view();
        let total = 0;
        for (let i = 0; i < self._args.length; i++) {
          total += self._args[i].byteLength + 1;
        }
        dv.setUint32(argcPtr >>> 0, self._args.length, true);
        dv.setUint32(argvBufSizePtr >>> 0, total, true);
        return ESUCCESS;
      },

      args_get(argvPtr, argvBufPtr) {
        const { u8, dv } = self._view();
        let p = argvPtr >>> 0;
        let bufP = argvBufPtr >>> 0;
        for (let i = 0; i < self._args.length; i++) {
          const bytes = self._args[i];
          dv.setUint32(p, bufP, true);
          p += 4;
          u8.set(bytes, bufP);
          u8[bufP + bytes.byteLength] = 0;
          bufP += bytes.byteLength + 1;
        }
        return ESUCCESS;
      },

      environ_sizes_get(countPtr, bufSizePtr) {
        const { dv } = self._view();
        let total = 0;
        for (let i = 0; i < self._env.length; i++) {
          total += self._env[i].byteLength + 1;
        }
        dv.setUint32(countPtr >>> 0, self._env.length, true);
        dv.setUint32(bufSizePtr >>> 0, total, true);
        return ESUCCESS;
      },

      environ_get(environPtr, environBufPtr) {
        const { u8, dv } = self._view();
        let p = environPtr >>> 0;
        let bufP = environBufPtr >>> 0;
        for (let i = 0; i < self._env.length; i++) {
          const bytes = self._env[i];
          dv.setUint32(p, bufP, true);
          p += 4;
          u8.set(bytes, bufP);
          u8[bufP + bytes.byteLength] = 0;
          bufP += bytes.byteLength + 1;
        }
        return ESUCCESS;
      },

      clock_res_get(clockId, resPtr) {
        const { dv } = self._view();
        if (clockId === 0) {
          dv.setBigUint64(resPtr >>> 0, 1_000_000n, true);
          return ESUCCESS;
        }
        if (clockId === 1 || clockId === 2 || clockId === 3) {
          dv.setBigUint64(resPtr >>> 0, 1n, true);
          return ESUCCESS;
        }
        return EINVAL;
      },

      clock_time_get(clockId, _precision, timePtr) {
        const { dv } = self._view();
        let ns;
        if (clockId === 0) {
          ns = BigInt(Date.now()) * 1_000_000n;
        } else if (clockId === 1 || clockId === 2 || clockId === 3) {
          ns = proc.hrtime.bigint();
        } else {
          return EINVAL;
        }
        dv.setBigUint64(timePtr >>> 0, ns, true);
        return ESUCCESS;
      },

      random_get(bufPtr, bufLen) {
        const { u8 } = self._view();
        const start = bufPtr >>> 0;
        const len = bufLen >>> 0;
        if (len > 0) {
          randomFillSync(u8.subarray(start, start + len));
        }
        return ESUCCESS;
      },

      sched_yield() {
        return ESUCCESS;
      },

      proc_exit(rval) {
        throw new WasiExit(rval >>> 0);
      },

      proc_raise(_sig) {
        return ENOSYS;
      },

      poll_oneoff(inPtr, outPtr, nsubscriptions, neventsPtr) {
        const { dv } = self._view();
        const count = nsubscriptions >>> 0;
        if (count === 0) {
          dv.setUint32(neventsPtr >>> 0, 0, true);
          return ESUCCESS;
        }
        let inOff = inPtr >>> 0;
        let outOff = outPtr >>> 0;
        for (let i = 0; i < count; i++) {
          const userdata = dv.getBigUint64(inOff, true);
          const tag = dv.getUint8(inOff + 8);
          dv.setBigUint64(outOff, userdata, true);
          dv.setUint16(outOff + 8, ESUCCESS, true);
          dv.setUint8(outOff + 10, tag);
          dv.setBigUint64(outOff + 16, 0n, true);
          dv.setUint16(outOff + 24, 0, true);
          inOff += 48;
          outOff += 32;
        }
        dv.setUint32(neventsPtr >>> 0, count, true);
        return ESUCCESS;
      },

      fd_prestat_get(fd, bufPtr) {
        const entry = self._fds.get(fd);
        if (!entry || entry.kind !== 'dir' || entry.preopenBytes === undefined) {
          return EBADF;
        }
        const { dv } = self._view();
        const p = bufPtr >>> 0;
        dv.setUint8(p, 0); // PREOPENTYPE_DIR
        dv.setUint32(p + 4, entry.preopenBytes.byteLength, true);
        return ESUCCESS;
      },

      fd_prestat_dir_name(fd, pathPtr, pathLen) {
        const entry = self._fds.get(fd);
        if (!entry || entry.kind !== 'dir' || entry.preopenBytes === undefined) {
          return EBADF;
        }
        const { u8 } = self._view();
        const len = Math.min(pathLen >>> 0, entry.preopenBytes.byteLength);
        u8.set(entry.preopenBytes.subarray(0, len), pathPtr >>> 0);
        return ESUCCESS;
      },

      fd_fdstat_get(fd, statPtr) {
        const entry = self._fds.get(fd);
        if (!entry) return EBADF;
        const { dv } = self._view();
        const p = statPtr >>> 0;
        let ft = FILETYPE_REGULAR_FILE;
        let flags = 0;
        let rights = RIGHTS_ALL_FILE;
        let inheriting = 0n;
        if (entry.kind === 'stdio') {
          ft = FILETYPE_CHARACTER_DEVICE;
          rights = RIGHTS_STDIO;
        } else if (entry.kind === 'dir') {
          ft = FILETYPE_DIRECTORY;
          rights = RIGHTS_ALL_DIR;
          inheriting = RIGHTS_ALL_FILE;
        } else if (entry.append) {
          flags = FDFLAGS_APPEND;
        }
        dv.setUint8(p, ft);
        dv.setUint8(p + 1, 0);
        dv.setUint16(p + 2, flags, true);
        dv.setUint32(p + 4, 0, true);
        dv.setBigUint64(p + 8, rights, true);
        dv.setBigUint64(p + 16, inheriting, true);
        return ESUCCESS;
      },

      fd_fdstat_set_flags(fd, flags) {
        const entry = self._fds.get(fd);
        if (!entry) return EBADF;
        if (entry.kind === 'file') {
          entry.append = (flags & FDFLAGS_APPEND) !== 0;
        }
        return ESUCCESS;
      },

      fd_fdstat_set_rights(fd, _base, _inheriting) {
        if (!self._fds.has(fd)) return EBADF;
        return ESUCCESS;
      },

      fd_filestat_get(fd, bufPtr) {
        const entry = self._fds.get(fd);
        if (!entry) return EBADF;
        const { dv } = self._view();
        const p = bufPtr >>> 0;
        if (entry.kind === 'stdio') {
          writeFilestat(dv, p, FILETYPE_CHARACTER_DEVICE, 0n, 0n, 0n, 0n, BigInt(fd + 1));
          return ESUCCESS;
        }
        if (entry.kind === 'file') {
          let at = 0n, mt = 0n, ct = 0n;
          try {
            const st = fs.statSync(entry.path);
            at = msToNsBigInt(st.atimeMs);
            mt = msToNsBigInt(st.mtimeMs);
            ct = msToNsBigInt(st.ctimeMs);
          } catch {}
          writeFilestat(
            dv,
            p,
            FILETYPE_REGULAR_FILE,
            BigInt(entry.buf.byteLength),
            at,
            mt,
            ct,
            hashPathIno(entry.path),
          );
          return ESUCCESS;
        }
        try {
          const st = fs.statSync(entry.path);
          writeFilestat(
            dv,
            p,
            statToFiletype(st),
            BigInt(st.size || 0),
            msToNsBigInt(st.atimeMs),
            msToNsBigInt(st.mtimeMs),
            msToNsBigInt(st.ctimeMs),
            hashPathIno(entry.path),
          );
          return ESUCCESS;
        } catch (err) {
          return mapFsError(err);
        }
      },

      fd_filestat_set_size(fd, size) {
        const entry = self._fds.get(fd);
        if (!entry) return EBADF;
        if (entry.kind !== 'file') return EINVAL;
        const newLen = Number(size);
        if (!Number.isSafeInteger(newLen) || newLen < 0 || newLen > MAX_WASI_FILE_BYTES) {
          return EINVAL;
        }
        const next = new U8(newLen);
        next.set(entry.buf.subarray(0, Math.min(entry.buf.byteLength, newLen)));
        entry.buf = next;
        entry.dirty = true;
        try {
          self._flushFile(entry);
          return ESUCCESS;
        } catch (err) {
          return mapFsError(err);
        }
      },

      fd_filestat_set_times(fd, _atim, _mtim, _fstFlags) {
        if (!self._fds.has(fd)) return EBADF;
        return ESUCCESS;
      },

      fd_read(fd, iovsPtr, iovsLen, nreadPtr) {
        const entry = self._fds.get(fd);
        if (!entry) return EBADF;
        const { u8, dv } = self._view();
        if (entry.kind === 'stdio') {
          if (entry.fd !== 0) return EBADF;
          dv.setUint32(nreadPtr >>> 0, 0, true);
          return ESUCCESS;
        }
        if (entry.kind !== 'file') return EISDIR;
        let total = 0;
        let p = iovsPtr >>> 0;
        const count = iovsLen >>> 0;
        for (let i = 0; i < count; i++) {
          const ptr = dv.getUint32(p, true);
          const len = dv.getUint32(p + 4, true);
          p += 8;
          const avail = Math.max(0, entry.buf.byteLength - entry.pos);
          const take = Math.min(len, avail);
          if (take > 0) {
            u8.set(entry.buf.subarray(entry.pos, entry.pos + take), ptr);
            entry.pos += take;
            total += take;
          }
          if (take < len) break;
        }
        dv.setUint32(nreadPtr >>> 0, total, true);
        return ESUCCESS;
      },

      fd_pread(fd, iovsPtr, iovsLen, offset, nreadPtr) {
        const entry = self._fds.get(fd);
        if (!entry) return EBADF;
        if (entry.kind === 'stdio') return ESPIPE;
        if (entry.kind !== 'file') return EISDIR;
        const { u8, dv } = self._view();
        let pos = Number(offset);
        if (pos < 0) return EINVAL;
        let total = 0;
        let p = iovsPtr >>> 0;
        const count = iovsLen >>> 0;
        for (let i = 0; i < count; i++) {
          const ptr = dv.getUint32(p, true);
          const len = dv.getUint32(p + 4, true);
          p += 8;
          const avail = Math.max(0, entry.buf.byteLength - pos);
          const take = Math.min(len, avail);
          if (take > 0) {
            u8.set(entry.buf.subarray(pos, pos + take), ptr);
            pos += take;
            total += take;
          }
          if (take < len) break;
        }
        dv.setUint32(nreadPtr >>> 0, total, true);
        return ESUCCESS;
      },

      fd_write(fd, iovsPtr, iovsLen, nwrittenPtr) {
        const entry = self._fds.get(fd);
        if (!entry) return EBADF;
        const { u8, dv } = self._view();
        const count = iovsLen >>> 0;
        let p = iovsPtr >>> 0;

        if (entry.kind === 'stdio') {
          if (entry.fd !== 1 && entry.fd !== 2) return EBADF;
          const stream = entry.fd === 1 ? proc.stdout : proc.stderr;
          let total = 0;
          for (let i = 0; i < count; i++) {
            const ptr = dv.getUint32(p, true);
            const len = dv.getUint32(p + 4, true);
            p += 8;
            if (len > 0) {
              stream.write(u8.slice(ptr, ptr + len));
              total += len;
            }
          }
          dv.setUint32(nwrittenPtr >>> 0, total, true);
          return ESUCCESS;
        }

        if (entry.kind !== 'file') return EISDIR;
        if (entry.append) entry.pos = entry.buf.byteLength;
        let total = 0;
        for (let i = 0; i < count; i++) {
          const ptr = dv.getUint32(p, true);
          const len = dv.getUint32(p + 4, true);
          p += 8;
          if (len === 0) continue;
          const end = entry.pos + len;
          if (end > MAX_WASI_FILE_BYTES) return EIO;
          if (end > entry.buf.byteLength) {
            const grown = new U8(end);
            grown.set(entry.buf);
            entry.buf = grown;
          }
          entry.buf.set(u8.subarray(ptr, ptr + len), entry.pos);
          entry.pos = end;
          entry.dirty = true;
          total += len;
        }
        try {
          self._flushFile(entry);
        } catch (err) {
          return mapFsError(err);
        }
        dv.setUint32(nwrittenPtr >>> 0, total, true);
        return ESUCCESS;
      },

      fd_pwrite(fd, iovsPtr, iovsLen, offset, nwrittenPtr) {
        const entry = self._fds.get(fd);
        if (!entry) return EBADF;
        if (entry.kind === 'stdio') return ESPIPE;
        if (entry.kind !== 'file') return EISDIR;
        const { u8, dv } = self._view();
        let pos = Number(offset);
        if (pos < 0) return EINVAL;
        let p = iovsPtr >>> 0;
        const count = iovsLen >>> 0;
        let total = 0;
        for (let i = 0; i < count; i++) {
          const ptr = dv.getUint32(p, true);
          const len = dv.getUint32(p + 4, true);
          p += 8;
          if (len === 0) continue;
          const end = pos + len;
          if (end > MAX_WASI_FILE_BYTES) return EIO;
          if (end > entry.buf.byteLength) {
            const grown = new U8(end);
            grown.set(entry.buf);
            entry.buf = grown;
          }
          entry.buf.set(u8.subarray(ptr, ptr + len), pos);
          pos = end;
          entry.dirty = true;
          total += len;
        }
        try {
          self._flushFile(entry);
        } catch (err) {
          return mapFsError(err);
        }
        dv.setUint32(nwrittenPtr >>> 0, total, true);
        return ESUCCESS;
      },

      fd_seek(fd, offset, whence, newoffsetPtr) {
        const entry = self._fds.get(fd);
        if (!entry) return EBADF;
        if (entry.kind === 'stdio') return ESPIPE;
        if (entry.kind !== 'file') return EISDIR;
        const off = Number(offset);
        let next;
        if (whence === 0) next = off; // SET
        else if (whence === 1) next = entry.pos + off; // CUR
        else if (whence === 2) next = entry.buf.byteLength + off; // END
        else return EINVAL;
        if (!Number.isSafeInteger(next) || next < 0) return EINVAL;
        entry.pos = next;
        const { dv } = self._view();
        dv.setBigUint64(newoffsetPtr >>> 0, BigInt(next), true);
        return ESUCCESS;
      },

      fd_tell(fd, offsetPtr) {
        const entry = self._fds.get(fd);
        if (!entry) return EBADF;
        if (entry.kind === 'stdio') return ESPIPE;
        if (entry.kind !== 'file') return EISDIR;
        const { dv } = self._view();
        dv.setBigUint64(offsetPtr >>> 0, BigInt(entry.pos), true);
        return ESUCCESS;
      },

      fd_sync(fd) {
        const entry = self._fds.get(fd);
        if (!entry) return EBADF;
        try {
          self._flushFile(entry);
          return ESUCCESS;
        } catch (err) {
          return mapFsError(err);
        }
      },

      fd_datasync(fd) {
        const entry = self._fds.get(fd);
        if (!entry) return EBADF;
        try {
          self._flushFile(entry);
          return ESUCCESS;
        } catch (err) {
          return mapFsError(err);
        }
      },

      fd_close(fd) {
        const entry = self._fds.get(fd);
        if (!entry) return EBADF;
        let rc = ESUCCESS;
        try {
          self._flushFile(entry);
        } catch (err) {
          rc = mapFsError(err);
        }
        self._fds.delete(fd);
        return rc;
      },

      fd_renumber(from, to) {
        const entry = self._fds.get(from);
        if (!entry) return EBADF;
        const prev = self._fds.get(to);
        if (prev) {
          try { self._flushFile(prev); } catch {}
        }
        self._fds.delete(from);
        self._fds.set(to, entry);
        return ESUCCESS;
      },

      fd_advise(fd, _offset, _len, _advice) {
        return self._fds.has(fd) ? ESUCCESS : EBADF;
      },

      fd_allocate(fd, offset, len) {
        const entry = self._fds.get(fd);
        if (!entry) return EBADF;
        if (entry.kind !== 'file') return EINVAL;
        const end = Number(offset + len);
        if (end > MAX_WASI_FILE_BYTES) return EIO;
        if (end > entry.buf.byteLength) {
          const grown = new U8(end);
          grown.set(entry.buf);
          entry.buf = grown;
          entry.dirty = true;
          try { self._flushFile(entry); } catch (err) { return mapFsError(err); }
        }
        return ESUCCESS;
      },

      fd_readdir(fd, bufPtr, bufLen, cookie, bufusedPtr) {
        const entry = self._fds.get(fd);
        if (!entry) return EBADF;
        if (entry.kind !== 'dir') return ENOTDIR;
        let dirents;
        try {
          dirents = fs.readdirSync(entry.path, { withFileTypes: true });
        } catch (err) {
          return mapFsError(err);
        }
        const { u8, dv } = self._view();
        const base = bufPtr >>> 0;
        const maxLen = bufLen >>> 0;
        let used = 0;
        const startIdx = Number(cookie);
        for (let i = startIdx; i < dirents.length; i++) {
          const de = dirents[i];
          const nameBytes = encoder.encode(de.name);
          const recSize = 24 + nameBytes.byteLength;
          if (used + 24 > maxLen) {
            used = maxLen;
            break;
          }
          const fullPath = entry.path === '/' ? '/' + de.name : entry.path + '/' + de.name;
          dv.setBigUint64(base + used, BigInt(i + 1), true);          // d_next
          dv.setBigUint64(base + used + 8, hashPathIno(fullPath), true); // d_ino
          dv.setUint32(base + used + 16, nameBytes.byteLength, true); // d_namlen
          let ft = FILETYPE_REGULAR_FILE;
          if (de.isDirectory()) ft = FILETYPE_DIRECTORY;
          else if (de.isSymbolicLink()) ft = FILETYPE_SYMBOLIC_LINK;
          dv.setUint8(base + used + 20, ft);
          used += 24;
          const copyLen = Math.min(nameBytes.byteLength, maxLen - used);
          u8.set(nameBytes.subarray(0, copyLen), base + used);
          used += copyLen;
          if (copyLen < nameBytes.byteLength) {
            break;
          }
        }
        dv.setUint32(bufusedPtr >>> 0, used, true);
        return ESUCCESS;
      },

      path_open(dirfd, _dirflags, pathPtr, pathLen, oflags, _rightsBase, _rightsInh, fdflags, openedFdPtr) {
        const dir = self._fds.get(dirfd);
        if (!dir) return EBADF;
        if (dir.kind !== 'dir') return ENOTDIR;
        if (self._fds.size >= MAX_WASI_FDS) return EIO;
        const rel = self._readString(pathPtr, pathLen);
        const resolved = resolveJailedPath(dir, rel);
        if (!resolved.ok) return resolved.errno;
        const target = resolved.path;

        let st = null;
        try {
          st = fs.statSync(target);
        } catch (err) {
          if (!err || err.code !== 'ENOENT') return mapFsError(err);
        }

        const wantDir = (oflags & OFLAGS_DIRECTORY) !== 0;
        const wantCreat = (oflags & OFLAGS_CREAT) !== 0;
        const wantExcl = (oflags & OFLAGS_EXCL) !== 0;
        const wantTrunc = (oflags & OFLAGS_TRUNC) !== 0;

        if (st !== null) {
          if (wantCreat && wantExcl) return EEXIST;
          if (st.isDirectory()) {
            if (wantTrunc) return EISDIR;
            const fd = self._allocFd();
            self._fds.set(fd, {
              kind: 'dir',
              path: target,
              root: dir.root,
            });
            const { dv } = self._view();
            dv.setUint32(openedFdPtr >>> 0, fd, true);
            return ESUCCESS;
          }
          if (wantDir) return ENOTDIR;
          let buf;
          try {
            if (wantTrunc) {
              buf = new U8(0);
              fs.writeFileSync(target, buf);
            } else {
              const raw = fs.readFileSync(target);
              buf = new U8(raw.buffer, raw.byteOffset, raw.byteLength).slice();
            }
          } catch (err) {
            return mapFsError(err);
          }
          const fd = self._allocFd();
          self._fds.set(fd, {
            kind: 'file',
            path: target,
            root: dir.root,
            buf,
            pos: 0,
            dirty: false,
            append: (fdflags & FDFLAGS_APPEND) !== 0,
          });
          const { dv } = self._view();
          dv.setUint32(openedFdPtr >>> 0, fd, true);
          return ESUCCESS;
        }

        if (!wantCreat || wantDir) return ENOENT;
        const empty = new U8(0);
        try {
          fs.writeFileSync(target, empty);
        } catch (err) {
          return mapFsError(err);
        }
        const fd = self._allocFd();
        self._fds.set(fd, {
          kind: 'file',
          path: target,
          root: dir.root,
          buf: empty,
          pos: 0,
          dirty: false,
          append: (fdflags & FDFLAGS_APPEND) !== 0,
        });
        const { dv } = self._view();
        dv.setUint32(openedFdPtr >>> 0, fd, true);
        return ESUCCESS;
      },

      path_filestat_get(dirfd, flags, pathPtr, pathLen, bufPtr) {
        const dir = self._fds.get(dirfd);
        if (!dir) return EBADF;
        if (dir.kind !== 'dir') return ENOTDIR;
        const rel = self._readString(pathPtr, pathLen);
        const resolved = resolveJailedPath(dir, rel);
        if (!resolved.ok) return resolved.errno;
        try {
          const follow = (flags & 1) !== 0;
          const st = follow ? fs.statSync(resolved.path) : fs.lstatSync(resolved.path);
          const { dv } = self._view();
          writeFilestat(
            dv,
            bufPtr >>> 0,
            statToFiletype(st),
            BigInt(st.size || 0),
            msToNsBigInt(st.atimeMs),
            msToNsBigInt(st.mtimeMs),
            msToNsBigInt(st.ctimeMs),
            hashPathIno(resolved.path),
          );
          return ESUCCESS;
        } catch (err) {
          return mapFsError(err);
        }
      },

      path_filestat_set_times(dirfd, _flags, pathPtr, pathLen, _atim, _mtim, _fstFlags) {
        const dir = self._fds.get(dirfd);
        if (!dir) return EBADF;
        if (dir.kind !== 'dir') return ENOTDIR;
        const rel = self._readString(pathPtr, pathLen);
        const resolved = resolveJailedPath(dir, rel);
        return resolved.ok ? ESUCCESS : resolved.errno;
      },

      path_create_directory(dirfd, pathPtr, pathLen) {
        const dir = self._fds.get(dirfd);
        if (!dir) return EBADF;
        if (dir.kind !== 'dir') return ENOTDIR;
        const rel = self._readString(pathPtr, pathLen);
        const resolved = resolveJailedPath(dir, rel);
        if (!resolved.ok) return resolved.errno;
        try {
          fs.mkdirSync(resolved.path);
          return ESUCCESS;
        } catch (err) {
          return mapFsError(err);
        }
      },

      path_unlink_file(dirfd, pathPtr, pathLen) {
        const dir = self._fds.get(dirfd);
        if (!dir) return EBADF;
        if (dir.kind !== 'dir') return ENOTDIR;
        const rel = self._readString(pathPtr, pathLen);
        const resolved = resolveJailedPath(dir, rel);
        if (!resolved.ok) return resolved.errno;
        try {
          fs.unlinkSync(resolved.path);
          return ESUCCESS;
        } catch (err) {
          return mapFsError(err);
        }
      },

      path_remove_directory(dirfd, pathPtr, pathLen) {
        const dir = self._fds.get(dirfd);
        if (!dir) return EBADF;
        if (dir.kind !== 'dir') return ENOTDIR;
        const rel = self._readString(pathPtr, pathLen);
        const resolved = resolveJailedPath(dir, rel);
        if (!resolved.ok) return resolved.errno;
        try {
          fs.rmdirSync(resolved.path);
          return ESUCCESS;
        } catch (err) {
          return mapFsError(err);
        }
      },

      path_rename(oldFd, oldPtr, oldLen, newFd, newPtr, newLen) {
        const d1 = self._fds.get(oldFd);
        const d2 = self._fds.get(newFd);
        if (!d1 || !d2) return EBADF;
        if (d1.kind !== 'dir' || d2.kind !== 'dir') return ENOTDIR;
        const r1 = resolveJailedPath(d1, self._readString(oldPtr, oldLen));
        if (!r1.ok) return r1.errno;
        const r2 = resolveJailedPath(d2, self._readString(newPtr, newLen));
        if (!r2.ok) return r2.errno;
        try {
          fs.renameSync(r1.path, r2.path);
          return ESUCCESS;
        } catch (err) {
          return mapFsError(err);
        }
      },

      path_link() { return ENOTSUP; },
      path_readlink() { return ENOTSUP; },
      path_symlink() { return ENOTSUP; },
      sock_accept() { return ENOTSUP; },
      sock_recv() { return ENOTSUP; },
      sock_send() { return ENOTSUP; },
      sock_shutdown() { return ENOTSUP; },
    };
  }

  getImportObject() {
    const key = this._version === 'unstable' ? 'wasi_unstable' : 'wasi_snapshot_preview1';
    return { [key]: this.wasiImport };
  }

  finalizeBindings(instance, options) {
    if (typeof instance !== 'object' || instance === null || typeof instance.exports !== 'object') {
      throw ERR_INVALID_ARG_TYPE('instance', 'WebAssembly.Instance', instance);
    }
    const mem = (options && options.memory) || instance.exports.memory;
    if (!(mem instanceof WebAssembly.Memory)) {
      throw ERR_INVALID_ARG_TYPE('instance.exports.memory', 'WebAssembly.Memory', mem);
    }
    this._memory = mem;
  }

  start(instance) {
    if (this._started) {
      throw makeNodeError(Error, 'ERR_WASI_ALREADY_STARTED', 'WASI instance has already started');
    }
    this.finalizeBindings(instance);
    const entry = instance.exports._start;
    if (typeof entry !== 'function') {
      throw ERR_INVALID_ARG_TYPE('instance.exports._start', 'function', entry);
    }
    this._started = true;
    try {
      entry();
      return 0;
    } catch (err) {
      if (err instanceof WasiExit) {
        if (this._returnOnExit) return err.code;
        proc.exit(err.code);
      }
      throw err;
    }
  }

  initialize(instance) {
    if (this._started) {
      throw makeNodeError(Error, 'ERR_WASI_ALREADY_STARTED', 'WASI instance has already started');
    }
    this.finalizeBindings(instance);
    const init = instance.exports._initialize;
    if (init !== undefined && typeof init !== 'function') {
      throw ERR_INVALID_ARG_TYPE('instance.exports._initialize', 'function', init);
    }
    this._started = true;
    if (typeof init === 'function') {
      try {
        init();
      } catch (err) {
        if (err instanceof WasiExit) {
          if (this._returnOnExit) return;
          proc.exit(err.code);
        }
        throw err;
      }
    }
  }
}

const wasi = { WASI };
export default wasi;
export { WASI };
