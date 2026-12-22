// The browser accepts only in-memory databases. SQL is executed by SQLite in
// a separate, per-run Wasm instance. Binary values cross as arrays of bytes.
function call(op, id, input) {
  const text = JSON.stringify([op, id, input]);
  if (text.length > 60000) throw new RangeError('SQLite input too large.');
  const [error, result] = JSON.parse(globalThis.__offscriptSQLite(text));
  if (error) throw Object.assign(new Error(error), { code: 'ERR_SQLITE_ERROR' });
  return result;
}

function encode(value) {
  if (value === null || typeof value === 'string' || Number.isFinite(value)) return value;
  if (ArrayBuffer.isView(value)) {
    if (value.byteLength > 60000) throw new RangeError('SQLite parameter too large.');
    return Array.from(new Uint8Array(value.buffer, value.byteOffset, value.byteLength));
  }
  throw new TypeError('SQLite accepts strings, finite numbers, byte views and null in the playground.');
}

function parameters(values) {
  const first = values[0];
  const params = [null];
  let i = 0;
  if (first !== null && typeof first === 'object' && !ArrayBuffer.isView(first)) {
    params[0] = Object.create(null);
    for (const key of Object.keys(first)) params[0][key] = encode(first[key]);
    i++;
  }
  for (; i < values.length; i++) params.push(encode(values[i]));
  return params;
}

function decode(row) {
  if (row === null) return undefined;
  Object.setPrototypeOf(row, null);
  for (const key of Object.keys(row)) {
    if (Array.isArray(row[key])) row[key] = Uint8Array.from(row[key]);
  }
  return row;
}

export class StatementSync {
  constructor(id, text) {
    this._id = id;
    this.sourceSQL = text;
  }
  run(...args) { return call('run', this._id, parameters(args)); }
  get(...args) { return decode(call('get', this._id, parameters(args))); }
  all(...args) { return call('all', this._id, parameters(args)).map(decode); }
  iterate(...args) { return this.all(...args)[Symbol.iterator](); }
  close() {
    if (this._id) call('finalize', this._id);
    this._id = 0;
  }
}

export class SQLTagStore {
  constructor(db, capacity) {
    if (!Number.isInteger(capacity) || capacity < 1 || capacity > 128) {
      throw new RangeError('Choose a SQL tag cache size between 1 and 128.');
    }
    this.db = db;
    this.capacity = capacity;
    this._cache = new Map();
  }
  get size() { return this._cache.size; }
  clear() {
    for (const stmt of this._cache.values()) stmt.close();
    this._cache.clear();
  }
  _statement(strings) {
    const sql = strings.join('?');
    let stmt = this._cache.get(sql);
    if (stmt) {
      this._cache.delete(sql);
    } else {
      if (this._cache.size >= this.capacity) {
        const oldest = this._cache.keys().next().value;
        this._cache.get(oldest).close();
        this._cache.delete(oldest);
      }
      stmt = this.db.prepare(sql);
    }
    this._cache.set(sql, stmt);
    return stmt;
  }
  run(strings, ...args) { return this._statement(strings).run(...args); }
  get(strings, ...args) { return this._statement(strings).get(...args); }
  all(strings, ...args) { return this._statement(strings).all(...args); }
  iterate(strings, ...args) { return this._statement(strings).iterate(...args); }
}

export class DatabaseSync {
  constructor(location, options = {}) {
    if (location !== ':memory:') throw new Error('Use :memory: for SQLite in the playground.');
    if (Object.keys(options).some(key => key !== 'open')) {
      throw new Error('Only the open option is available for SQLite in the playground.');
    }
    this._id = 0;
    if (options.open !== false) this.open();
  }
  get isOpen() { return this._id !== 0; }
  get isTransaction() { return this.isOpen && call('transaction', this._id); }
  open() {
    if (this.isOpen) throw new Error('Database already open.');
    this._id = call('open');
  }
  exec(sql) { call('exec', this._id, sql); }
  prepare(sql) { return new StatementSync(call('prepare', this._id, sql), sql); }
  createTagStore(size = 32) { return new SQLTagStore(this, size); }
  close() {
    if (this.isOpen) call('close', this._id);
    this._id = 0;
  }
}

export default { DatabaseSync, StatementSync, SQLTagStore };
