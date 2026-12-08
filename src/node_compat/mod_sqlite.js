// node:sqlite — Sandboxed SQLite (DatabaseSync, StatementSync, SQLTagStore)
// over Offscript's virtual SQLite VFS (src/node_compat/sqlite_host.rs).
//
// Never touches host OS disks: `:memory:` runs in bounded host RAM, and file
// paths go through either `Host::sqlite_open` (page-level `SqliteStorage`) or
// the automatic `Host::fs_read_file` / `Host::fs_write_file` fallback.
import { writeFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';

const core = __es.node_core;
const Buffer = core.Buffer;
const { makeNodeError, ERR_INVALID_ARG_TYPE, ERR_OUT_OF_RANGE } = core.errors;
const U8 = Uint8Array;
const isView = ArrayBuffer.isView;
const ObjectCreate = Object.create;
const ObjectFreeze = Object.freeze;
const NumberIsSafeInteger = Number.isSafeInteger;
const SymbolDispose = typeof Symbol.dispose === 'symbol' ? Symbol.dispose : Symbol.for('nodejs.dispose');

const encoder = new TextEncoder();
const decoder = new TextDecoder();

const hostCall = typeof __es.node_fs_call === 'function' ? __es.node_fs_call : null;
const hostLastError = typeof __es.node_last_error === 'function' ? __es.node_last_error : () => null;
const kEmpty = new U8(0);
if (typeof __es.node_io_bind === 'function') __es.node_io_bind(kEmpty);

const OP_OPEN = 100;
const OP_CLOSE = 101;
const OP_EXEC = 102;
const OP_PREPARE = 103;
const OP_STMT_CLOSE = 104;
const OP_STMT_RUN = 105;
const OP_STMT_GET = 106;
const OP_STMT_ALL = 107;
const OP_STMT_ITER_START = 108;
const OP_STMT_ITER_NEXT = 109;
const OP_STMT_RESET = 110;
const OP_STMT_COLUMNS = 111;
const OP_STMT_EXPANDED_SQL = 112;
const OP_DB_INFO = 113;
const OP_ENABLE_DEFENSIVE = 114;
const OP_SERIALIZE = 115;
const OP_DESERIALIZE = 116;

const constants = ObjectFreeze({
  SQLITE_CHANGESET_OMIT: 0,
  SQLITE_CHANGESET_REPLACE: 1,
  SQLITE_CHANGESET_ABORT: 2,
  SQLITE_CHANGESET_DATA: 1,
  SQLITE_CHANGESET_NOTFOUND: 2,
  SQLITE_CHANGESET_CONFLICT: 3,
  SQLITE_CHANGESET_CONSTRAINT: 4,
  SQLITE_CHANGESET_FOREIGN_KEY: 5,
  SQLITE_OK: 0,
  SQLITE_DENY: 1,
  SQLITE_IGNORE: 2,
  SQLITE_CREATE_INDEX: 1,
  SQLITE_CREATE_TABLE: 2,
  SQLITE_CREATE_TEMP_INDEX: 3,
  SQLITE_CREATE_TEMP_TABLE: 4,
  SQLITE_CREATE_TEMP_TRIGGER: 5,
  SQLITE_CREATE_TEMP_VIEW: 6,
  SQLITE_CREATE_TRIGGER: 7,
  SQLITE_CREATE_VIEW: 8,
  SQLITE_DELETE: 9,
  SQLITE_DROP_INDEX: 10,
  SQLITE_DROP_TABLE: 11,
  SQLITE_DROP_TEMP_INDEX: 12,
  SQLITE_DROP_TEMP_TABLE: 13,
  SQLITE_DROP_TEMP_TRIGGER: 14,
  SQLITE_DROP_TEMP_VIEW: 15,
  SQLITE_DROP_TRIGGER: 16,
  SQLITE_DROP_VIEW: 17,
  SQLITE_INSERT: 18,
  SQLITE_PRAGMA: 19,
  SQLITE_READ: 20,
  SQLITE_SELECT: 21,
  SQLITE_TRANSACTION: 22,
  SQLITE_UPDATE: 23,
  SQLITE_ATTACH: 24,
  SQLITE_DETACH: 25,
  SQLITE_ALTER_TABLE: 26,
  SQLITE_REINDEX: 27,
  SQLITE_ANALYZE: 28,
  SQLITE_CREATE_VTABLE: 29,
  SQLITE_DROP_VTABLE: 30,
  SQLITE_FUNCTION: 31,
  SQLITE_SAVEPOINT: 32,
  SQLITE_COPY: 0,
  SQLITE_RECURSIVE: 33,
});

function throwHostError() {
  const raw = hostLastError() || 'ERR_SQLITE_ERROR\n1\nSQL logic error\nSQLite operation failed';
  const nl = raw.indexOf('\n');
  const code = nl >= 0 ? raw.slice(0, nl) : 'ERR_SQLITE_ERROR';
  const rest = nl >= 0 ? raw.slice(nl + 1) : raw;
  if (code === 'ERR_SQLITE_ERROR') {
    const nl2 = rest.indexOf('\n');
    const errcode = nl2 >= 0 ? Number(rest.slice(0, nl2)) : 1;
    const afterCode = nl2 >= 0 ? rest.slice(nl2 + 1) : rest;
    const nl3 = afterCode.indexOf('\n');
    const errstr = nl3 >= 0 ? afterCode.slice(0, nl3) : 'SQL logic error';
    const message = nl3 >= 0 ? afterCode.slice(nl3 + 1) : afterCode;
    const err = new Error(message || errstr);
    err.code = 'ERR_SQLITE_ERROR';
    err.errcode = errcode;
    err.errstr = errstr;
    throw err;
  }
  if (code === 'ERR_OUT_OF_RANGE') {
    throw makeNodeError(RangeError, 'ERR_OUT_OF_RANGE', rest);
  }
  if (code === 'ERR_INVALID_ARG_TYPE') {
    throw makeNodeError(TypeError, 'ERR_INVALID_ARG_TYPE', rest);
  }
  throw makeNodeError(Error, code || 'ERR_SQLITE_ERROR', rest);
}

function callHost(op, metaObj, dataBytes) {
  if (hostCall === null) {
    throw makeNodeError(Error, 'ERR_SQLITE_ERROR', 'node:sqlite host bridge is unavailable');
  }
  const metaBytes = encoder.encode(JSON.stringify(metaObj));
  const res = hostCall(op, metaBytes, dataBytes || kEmpty);
  if (typeof res === 'number') {
    if (res < 0) throwHostError();
    return null;
  }
  return res;
}

function callJson(op, metaObj, dataBytes) {
  const res = callHost(op, metaObj, dataBytes);
  if (res === null) return null;
  return JSON.parse(decoder.decode(res));
}

function normalizeLocation(loc) {
  if (loc instanceof URL) {
    return fileURLToPath(loc);
  }
  if (isView(loc)) {
    return Buffer.from(loc.buffer, loc.byteOffset, loc.byteLength).toString('utf8');
  }
  if (typeof loc !== 'string') {
    throw ERR_INVALID_ARG_TYPE('location', ['string', 'Buffer', 'URL'], loc);
  }
  return loc;
}

function isPlainNamedParamObject(val) {
  if (val === null || typeof val !== 'object') return false;
  if (isView(val) || val instanceof ArrayBuffer || Array.isArray(val)) return false;
  return true;
}

function toU8(view) {
  if (view instanceof U8 && view.constructor === U8) return view;
  return new U8(view.buffer, view.byteOffset, view.byteLength);
}

function packBindArgs(args) {
  let namedSrc = null;
  let posStart = 0;
  if (args.length > 0 && isPlainNamedParamObject(args[0])) {
    namedSrc = args[0];
    posStart = 1;
  }
  const blobParts = [];
  let blobOffset = 0;

  function encodeVal(val, label) {
    if (val === null || val === undefined) return null;
    const t = typeof val;
    if (t === 'string') return val;
    if (t === 'number') {
      if (Number.isFinite(val)) return val;
      if (Number.isNaN(val)) return null;
      return { $f: val > 0 ? 'Infinity' : '-Infinity' };
    }
    if (t === 'bigint') {
      return { $i: val.toString() };
    }
    if (isView(val)) {
      const u8 = toU8(val);
      const off = blobOffset;
      const len = u8.byteLength;
      if (len > 0) {
        blobParts.push(u8);
        blobOffset += len;
      }
      return { $b: [off, len] };
    }
    throw makeNodeError(
      TypeError,
      'ERR_INVALID_ARG_TYPE',
      'Provided value cannot be bound to SQLite parameter ' + label + '.',
    );
  }

  let named = null;
  if (namedSrc !== null) {
    named = ObjectCreate(null);
    const keys = Object.keys(namedSrc);
    for (let i = 0; i < keys.length; i++) {
      const k = keys[i];
      named[k] = encodeVal(namedSrc[k], k);
    }
  }

  const pos = [];
  for (let i = posStart; i < args.length; i++) {
    pos.push(encodeVal(args[i], String(i - posStart + 1)));
  }

  let blobData = kEmpty;
  if (blobParts.length === 1) {
    blobData = blobParts[0];
  } else if (blobParts.length > 1) {
    blobData = new U8(blobOffset);
    let at = 0;
    for (let i = 0; i < blobParts.length; i++) {
      blobData.set(blobParts[i], at);
      at += blobParts[i].byteLength;
    }
  }

  return { named, pos, blobData };
}

function hydrateCell(val, frameBytes, blobBase) {
  if (val === null || typeof val !== 'object') return val;
  if (typeof val.$i === 'string') return BigInt(val.$i);
  if (typeof val.$f === 'string') return val.$f === 'Infinity' ? Infinity : -Infinity;
  if (Array.isArray(val.$b)) {
    const off = val.$b[0];
    const len = val.$b[1];
    const view = frameBytes.subarray(blobBase + off, blobBase + off + len);
    // Avoid pinning a large multi-row frame buffer behind a tiny BLOB slice.
    return len * 2 >= frameBytes.byteLength ? view : view.slice();
  }
  return val;
}

function decodeRow(cols, rawRow, frameBytes, blobBase) {
  if (cols === null) {
    const out = new Array(rawRow.length);
    for (let i = 0; i < rawRow.length; i++) {
      out[i] = hydrateCell(rawRow[i], frameBytes, blobBase);
    }
    return out;
  }
  const obj = ObjectCreate(null);
  for (let i = 0; i < cols.length; i++) {
    obj[cols[i]] = hydrateCell(rawRow[i], frameBytes, blobBase);
  }
  return obj;
}

function decodeFrame(frameBytes) {
  const jsonLen = (frameBytes[0] | (frameBytes[1] << 8) | (frameBytes[2] << 16) | (frameBytes[3] << 24)) >>> 0;
  const parsed = JSON.parse(decoder.decode(frameBytes.subarray(4, 4 + jsonLen)));
  return { parsed, blobBase: 4 + jsonLen };
}

function convertCount(strVal, readBigInts) {
  const bi = BigInt(strVal);
  if (readBigInts) return bi;
  const n = Number(bi);
  if (!NumberIsSafeInteger(n)) {
    throw makeNodeError(
      RangeError,
      'ERR_OUT_OF_RANGE',
      'Value is too large to be represented as a JavaScript number: ' + strVal,
    );
  }
  return n;
}

const kInternal = Symbol('kInternal');

class StatementSync {
  constructor(token, db, stmtId, sourceSQL) {
    if (token !== kInternal) {
      throw makeNodeError(TypeError, 'ERR_ILLEGAL_CONSTRUCTOR', 'Illegal constructor');
    }
    this._db = db;
    this._id = stmtId;
    this._sourceSQL = sourceSQL;
    this._closed = false;
    this._readBigInts = db._readBigInts;
    this._returnArrays = db._returnArrays;
    this._allowBare = db._allowBare;
    this._allowUnknown = db._allowUnknown;
  }

  _ensureOpen() {
    if (this._closed || this._db._id === 0) {
      throw makeNodeError(Error, 'ERR_INVALID_STATE', 'statement or database is closed');
    }
  }

  get sourceSQL() {
    return this._sourceSQL;
  }

  get expandedSQL() {
    this._ensureOpen();
    return callJson(OP_STMT_EXPANDED_SQL, { stmt: this._id });
  }

  setAllowBareNamedParameters(enabled) {
    if (typeof enabled !== 'boolean') {
      throw ERR_INVALID_ARG_TYPE('enabled', 'boolean', enabled);
    }
    this._allowBare = enabled;
  }

  setAllowUnknownNamedParameters(enabled) {
    if (typeof enabled !== 'boolean') {
      throw ERR_INVALID_ARG_TYPE('enabled', 'boolean', enabled);
    }
    this._allowUnknown = enabled;
  }

  setReadBigInts(enabled) {
    if (typeof enabled !== 'boolean') {
      throw ERR_INVALID_ARG_TYPE('enabled', 'boolean', enabled);
    }
    this._readBigInts = enabled;
  }

  setReturnArrays(enabled) {
    if (typeof enabled !== 'boolean') {
      throw ERR_INVALID_ARG_TYPE('enabled', 'boolean', enabled);
    }
    this._returnArrays = enabled;
  }

  columns() {
    this._ensureOpen();
    const list = callJson(OP_STMT_COLUMNS, { stmt: this._id }) || [];
    const out = new Array(list.length);
    for (let i = 0; i < list.length; i++) {
      const c = list[i];
      const meta = ObjectCreate(null);
      meta.column = c.column;
      meta.database = c.database;
      meta.name = c.name;
      meta.table = c.table;
      meta.type = c.type;
      out[i] = meta;
    }
    return out;
  }

  run(...args) {
    this._ensureOpen();
    const { named, pos, blobData } = packBindArgs(args);
    const res = callJson(OP_STMT_RUN, {
      stmt: this._id,
      named,
      pos,
      allowBare: this._allowBare,
      allowUnknown: this._allowUnknown,
    }, blobData);
    return {
      changes: convertCount(res.changes, this._readBigInts),
      lastInsertRowid: convertCount(res.lastInsertRowid, this._readBigInts),
    };
  }

  get(...args) {
    this._ensureOpen();
    const { named, pos, blobData } = packBindArgs(args);
    const frame = callHost(OP_STMT_GET, {
      stmt: this._id,
      named,
      pos,
      allowBare: this._allowBare,
      allowUnknown: this._allowUnknown,
      readBigInts: this._readBigInts,
      returnArrays: this._returnArrays,
    }, blobData);
    if (frame === null) return undefined;
    const { parsed, blobBase } = decodeFrame(frame);
    return decodeRow(parsed.cols, parsed.row, frame, blobBase);
  }

  all(...args) {
    this._ensureOpen();
    const { named, pos, blobData } = packBindArgs(args);
    const frame = callHost(OP_STMT_ALL, {
      stmt: this._id,
      named,
      pos,
      allowBare: this._allowBare,
      allowUnknown: this._allowUnknown,
      readBigInts: this._readBigInts,
      returnArrays: this._returnArrays,
    }, blobData);
    if (frame === null) return [];
    const { parsed, blobBase } = decodeFrame(frame);
    const rows = parsed.rows;
    const cols = parsed.cols;
    const out = new Array(rows.length);
    for (let i = 0; i < rows.length; i++) {
      out[i] = decodeRow(cols, rows[i], frame, blobBase);
    }
    return out;
  }

  iterate(...args) {
    this._ensureOpen();
    const { named, pos, blobData } = packBindArgs(args);
    callHost(OP_STMT_ITER_START, {
      stmt: this._id,
      named,
      pos,
      allowBare: this._allowBare,
      allowUnknown: this._allowUnknown,
    }, blobData);
    const stmt = this;
    let done = false;
    return {
      next() {
        if (done) return { value: undefined, done: true };
        if (stmt._closed || stmt._db._id === 0) {
          done = true;
          return { value: undefined, done: true };
        }
        const frame = callHost(OP_STMT_ITER_NEXT, {
          stmt: stmt._id,
          readBigInts: stmt._readBigInts,
          returnArrays: stmt._returnArrays,
        });
        if (frame === null) {
          done = true;
          return { value: undefined, done: true };
        }
        const { parsed, blobBase } = decodeFrame(frame);
        return { value: decodeRow(parsed.cols, parsed.row, frame, blobBase), done: false };
      },
      return() {
        if (!done) {
          done = true;
          if (!stmt._closed && stmt._db._id !== 0) {
            callHost(OP_STMT_RESET, { stmt: stmt._id });
          }
        }
        return { value: undefined, done: true };
      },
      [Symbol.iterator]() {
        return this;
      },
    };
  }

  close() {
    if (!this._closed) {
      this._closed = true;
      if (this._db._id !== 0) {
        callHost(OP_STMT_CLOSE, { stmt: this._id });
      }
    }
  }
}

class SQLTagStore {
  constructor(db, capacity) {
    this._db = db;
    this._capacity = capacity;
    this._cache = new Map();
  }

  get db() {
    return this._db;
  }

  get capacity() {
    return this._capacity;
  }

  get size() {
    return this._cache.size;
  }

  clear() {
    for (const stmt of this._cache.values()) {
      stmt.close();
    }
    this._cache.clear();
  }

  _getStmt(strings) {
    if (!Array.isArray(strings) || strings.length === 0) {
      throw ERR_INVALID_ARG_TYPE('strings', 'TemplateStringsArray', strings);
    }
    const key = strings.join('\0');
    let stmt = this._cache.get(key);
    if (stmt !== undefined && !stmt._closed) {
      // Refresh LRU position.
      this._cache.delete(key);
      this._cache.set(key, stmt);
      return stmt;
    }
    let sql = strings[0];
    for (let i = 1; i < strings.length; i++) {
      sql += '?' + strings[i];
    }
    stmt = this._db.prepare(sql);
    if (this._capacity > 0) {
      if (this._cache.size >= this._capacity) {
        const oldestKey = this._cache.keys().next().value;
        const oldest = this._cache.get(oldestKey);
        this._cache.delete(oldestKey);
        if (oldest) oldest.close();
      }
      this._cache.set(key, stmt);
    }
    return stmt;
  }

  all(strings, ...values) {
    return this._getStmt(strings).all(...values);
  }

  get(strings, ...values) {
    return this._getStmt(strings).get(...values);
  }

  run(strings, ...values) {
    return this._getStmt(strings).run(...values);
  }

  iterate(strings, ...values) {
    return this._getStmt(strings).iterate(...values);
  }
}

class DatabaseSync {
  constructor(location, options) {
    const loc = normalizeLocation(location);
    if (options !== undefined && (typeof options !== 'object' || options === null)) {
      throw ERR_INVALID_ARG_TYPE('options', 'Object', options);
    }
    const opts = options || {};
    if (opts.allowExtension === true) {
      throw makeNodeError(
        Error,
        'ERR_SQLITE_ERROR',
        'SQLite loadable extensions are disabled in the sandboxed runtime',
      );
    }
    this._rawLocation = loc;
    this._isMemory = loc === ':memory:' || loc === '';
    this._readOnly = Boolean(opts.readOnly);
    this._foreignKeys = opts.enableForeignKeyConstraints !== undefined
      ? Boolean(opts.enableForeignKeyConstraints)
      : true;
    this._doubleQuotedStrings = Boolean(opts.enableDoubleQuotedStringLiterals);
    this._defensive = opts.defensive !== undefined ? Boolean(opts.defensive) : true;
    this._readBigInts = Boolean(opts.readBigInts);
    this._returnArrays = Boolean(opts.returnArrays);
    this._allowBare = opts.allowBareNamedParameters !== undefined
      ? Boolean(opts.allowBareNamedParameters)
      : true;
    this._allowUnknown = Boolean(opts.allowUnknownNamedParameters);
    this._id = 0;
    this._location = null;

    const shouldOpen = opts.open !== undefined ? Boolean(opts.open) : true;
    if (shouldOpen) {
      this.open();
    }
  }

  get isOpen() {
    return this._id !== 0;
  }

  get isTransaction() {
    if (this._id === 0) return false;
    const info = callJson(OP_DB_INFO, { db: this._id });
    return Boolean(info && info.isTransaction);
  }

  open() {
    if (this._id !== 0) {
      throw makeNodeError(Error, 'ERR_INVALID_STATE', 'database is already open');
    }
    const res = callJson(OP_OPEN, {
      path: this._rawLocation,
      isMemory: this._isMemory,
      readOnly: this._readOnly,
      foreignKeys: this._foreignKeys,
      doubleQuotedStrings: this._doubleQuotedStrings,
      defensive: this._defensive,
    });
    this._id = res.db;
    this._location = res.location;
  }

  close() {
    if (this._id === 0) {
      throw makeNodeError(Error, 'ERR_INVALID_STATE', 'database is not open');
    }
    const id = this._id;
    this._id = 0;
    callHost(OP_CLOSE, { db: id });
  }

  exec(sql) {
    if (typeof sql !== 'string') {
      throw ERR_INVALID_ARG_TYPE('sql', 'string', sql);
    }
    if (this._id === 0) {
      throw makeNodeError(Error, 'ERR_INVALID_STATE', 'database is not open');
    }
    callHost(OP_EXEC, { db: this._id, sql });
  }

  prepare(sql) {
    if (typeof sql !== 'string') {
      throw ERR_INVALID_ARG_TYPE('sql', 'string', sql);
    }
    if (this._id === 0) {
      throw makeNodeError(Error, 'ERR_INVALID_STATE', 'database is not open');
    }
    const res = callJson(OP_PREPARE, { db: this._id, sql });
    return new StatementSync(kInternal, this, res.stmt, res.sourceSQL);
  }

  location(dbName) {
    if (this._id === 0) {
      throw makeNodeError(Error, 'ERR_INVALID_STATE', 'database is not open');
    }
    if (dbName !== undefined && typeof dbName !== 'string') {
      throw ERR_INVALID_ARG_TYPE('dbName', 'string', dbName);
    }
    if (dbName !== undefined && dbName !== 'main') return null;
    return this._location;
  }

  enableDefensive(active) {
    if (typeof active !== 'boolean') {
      throw ERR_INVALID_ARG_TYPE('active', 'boolean', active);
    }
    if (this._id === 0) {
      throw makeNodeError(Error, 'ERR_INVALID_STATE', 'database is not open');
    }
    this._defensive = active;
    callHost(OP_ENABLE_DEFENSIVE, { db: this._id, active });
  }

  enableLoadExtension(allow) {
    if (typeof allow !== 'boolean') {
      throw ERR_INVALID_ARG_TYPE('allow', 'boolean', allow);
    }
    if (allow) {
      throw makeNodeError(
        Error,
        'ERR_SQLITE_ERROR',
        'SQLite loadable extensions are disabled in the sandboxed runtime',
      );
    }
  }

  loadExtension() {
    throw makeNodeError(
      Error,
      'ERR_SQLITE_ERROR',
      'SQLite loadable extensions are disabled in the sandboxed runtime',
    );
  }

  serialize(options) {
    if (this._id === 0) {
      throw makeNodeError(Error, 'ERR_INVALID_STATE', 'database is not open');
    }
    const name = options && options.name !== undefined ? String(options.name) : 'main';
    const bytes = callHost(OP_SERIALIZE, { db: this._id, name });
    return bytes || new U8(0);
  }

  deserialize(buffer, options) {
    if (this._id === 0) {
      throw makeNodeError(Error, 'ERR_INVALID_STATE', 'database is not open');
    }
    if (!isView(buffer)) {
      throw ERR_INVALID_ARG_TYPE('buffer', ['Uint8Array', 'Buffer', 'TypedArray', 'DataView'], buffer);
    }
    const name = options && options.name !== undefined ? String(options.name) : 'main';
    callHost(OP_DESERIALIZE, { db: this._id, name }, toU8(buffer));
  }

  createTagStore(maxSize = 1000) {
    if (typeof maxSize !== 'number' || !Number.isInteger(maxSize) || maxSize < 0) {
      throw ERR_OUT_OF_RANGE('maxSize', '>= 0', maxSize);
    }
    return new SQLTagStore(this, maxSize);
  }

  function() {
    throw makeNodeError(
      Error,
      'ERR_NOT_IMPLEMENTED',
      'DatabaseSync.prototype.function() custom JS SQL functions are not yet implemented',
    );
  }

  aggregate() {
    throw makeNodeError(
      Error,
      'ERR_NOT_IMPLEMENTED',
      'DatabaseSync.prototype.aggregate() custom JS SQL aggregates are not yet implemented',
    );
  }

  createSession() {
    throw makeNodeError(
      Error,
      'ERR_NOT_IMPLEMENTED',
      'DatabaseSync.prototype.createSession() is not yet implemented',
    );
  }

  applyChangeset() {
    throw makeNodeError(
      Error,
      'ERR_NOT_IMPLEMENTED',
      'DatabaseSync.prototype.applyChangeset() is not yet implemented',
    );
  }

  setAuthorizer() {
    throw makeNodeError(
      Error,
      'ERR_NOT_IMPLEMENTED',
      'DatabaseSync.prototype.setAuthorizer() is not yet implemented',
    );
  }

  [SymbolDispose]() {
    if (this._id !== 0) {
      this.close();
    }
  }
}

class Session {
  constructor() {
    throw makeNodeError(TypeError, 'ERR_ILLEGAL_CONSTRUCTOR', 'Illegal constructor');
  }
}

async function backup(sourceDb, path, options) {
  if (!(sourceDb instanceof DatabaseSync)) {
    throw ERR_INVALID_ARG_TYPE('sourceDb', 'DatabaseSync', sourceDb);
  }
  const dest = normalizeLocation(path);
  const name = options && options.source !== undefined ? String(options.source) : 'main';
  const bytes = sourceDb.serialize({ name });
  await writeFile(dest, bytes);
  return Math.ceil(bytes.byteLength / 4096);
}

const sqlite = {
  DatabaseSync,
  StatementSync,
  SQLTagStore,
  Session,
  backup,
  constants,
};

export default sqlite;
export { DatabaseSync, StatementSync, SQLTagStore, Session, backup, constants };
