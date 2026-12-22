// Worker side of node:sqlite. Only the compiled module persists between runs.
// The guest passes JSON and opaque IDs, never pointers into SQLite's memory.
'use strict';

self.offscriptSQLite = (() => {
  const LIMIT = 60000; // Leave room in the 65,536 code unit bridge for errors.
  const encoder = new TextEncoder();
  const decoder = new TextDecoder('utf-8', { ignoreBOM: true });
  let module, session;
  const env = {
    emscripten_get_heap_max: () => 8 << 20,
    emscripten_resize_heap: () => 0,
    emscripten_date_now: Date.now,
    emscripten_get_now: () => performance.now(),
  };
  const wasi = {};
  const unavailable = () => 52; // WASI ENOSYS
  const unavailableSyscall = () => -52;

  // Adapt a JS progress callback to SQLite's indirect function table.
  // (module (import "e" "f" (func (param i32) (result i32))) (export "f" (func 0)))
  const progress = new WebAssembly.Module(Uint8Array.of(
    0,97,115,109,1,0,0,0, 1,6,1,96,1,127,1,127, 2,7,1,1,101,1,102,0,0, 7,5,1,1,102,0,0
  ));

  function createSession() {
    // 8 MiB for the entire instance, including the C stack and all databases.
    // No Emscripten filesystem, JS glue, storage, process or network access.
    const memory = new WebAssembly.Memory({ initial: 128, maximum: 128 });
    const heap = new Uint8Array(memory.buffer);
    const { exports: sql } = new WebAssembly.Instance(module, {
      env: { ...env, memory }, wasi_snapshot_preview1: wasi,
    });
    sql.__wasm_call_ctors();
    const slot = new Uint32Array(memory.buffer, sql.malloc(4), 1);
    const databases = new Map();
    const statements = new Map();
    let nextId = 1, ticks;
    const table = sql.__indirect_function_table;
    const callback = table.grow(1);
    table.set(callback, new WebAssembly.Instance(progress, { e: { f: () => --ticks <= 0 } }).exports.f);

    function string(ptr, size) {
      if (!ptr) return '';
      const end = size === undefined ? heap.indexOf(0, ptr) : ptr + size;
      return decoder.decode(heap.subarray(ptr, end));
    }

    function withBytes(value, fn) {
      const bytes = typeof value === 'string' ? encoder.encode(value) : value;
      const ptr = sql.malloc(bytes.length + 1);
      if (!ptr) throw new Error('SQLite is out of memory.');
      try {
        heap.set(bytes, ptr);
        heap[ptr + bytes.length] = 0;
        return fn(ptr, bytes.length);
      } finally {
        sql.free(ptr);
      }
    }

    function check(db, code) {
      if (code) throw new Error(string(sql.sqlite3_errmsg(db)) || 'SQLite error ' + code);
    }

    function close(id, db) {
      for (const [key, stmt] of statements) {
        if (stmt.db === db) {
          sql.sqlite3_finalize(stmt.ptr);
          statements.delete(key);
        }
      }
      sql.sqlite3_close_v2(db);
      databases.delete(id);
    }

    function open() {
      if (databases.size >= 8) throw new Error('Close a database before opening another (limit 8).');
      slot[0] = 0;
      // SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_MEMORY
      const code = withBytes(':memory:', ptr => sql.sqlite3_open_v2(ptr, slot.byteOffset, 0x86, 0));
      const db = slot[0];
      try {
        check(db, code);
        sql.sqlite3_limit(db, 7, 0); // SQLITE_LIMIT_ATTACHED, also blocks VACUUM INTO.
        sql.sqlite3_limit(db, 0, 1 << 20); // SQLITE_LIMIT_LENGTH
        sql.sqlite3_limit(db, 2, 128); // SQLITE_LIMIT_COLUMN
        sql.sqlite3_limit(db, 9, 256); // SQLITE_LIMIT_VARIABLE_NUMBER
        sql.sqlite3_progress_handler(db, 1000, callback, 0);
        exec(db, 'PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY');
      } catch (error) {
        if (db) sql.sqlite3_close_v2(db);
        throw error;
      }
      databases.set(nextId, db);
      return nextId++;
    }

    function exec(db, text) {
      check(db, withBytes(text, ptr => sql.sqlite3_exec(db, ptr, 0, 0, 0)));
    }

    function prepare(db, text) {
      if (statements.size >= 128) throw new Error('Close a statement before preparing another (limit 128).');
      check(db, withBytes(text, (ptr, n) => sql.sqlite3_prepare_v2(db, ptr, n, slot.byteOffset, 0)));
      const ptr = slot[0];
      if (!ptr) throw new Error('Expected a SQL statement.');
      const names = new Map(), positions = [];
      const count = sql.sqlite3_bind_parameter_count(ptr);
      for (let i = 1; i <= count; ++i) {
        const key = string(sql.sqlite3_bind_parameter_name(ptr, i));
        if (!key || key[0] === '?') positions.push(i);
        else {
          names.set(key, i);
          const bare = key.slice(1);
          names.set(bare, names.has(bare) ? 0 : i);
        }
      }
      statements.set(nextId, { db, ptr, names, positions });
      return nextId++;
    }

    function bind(stmt, index, value) {
      const { db, ptr } = stmt;
      let code;
      if (value === null) code = sql.sqlite3_bind_null(ptr, index);
      else if (Number.isSafeInteger(value)) code = sql.sqlite3_bind_int64(ptr, index, BigInt(value));
      else if (Number.isFinite(value)) code = sql.sqlite3_bind_double(ptr, index, value);
      else if (typeof value === 'string' || Array.isArray(value)) {
        // SQLITE_TRANSIENT copies before the temporary input is released.
        const write = typeof value === 'string' ? sql.sqlite3_bind_text : sql.sqlite3_bind_blob;
        code = withBytes(value, (p, size) => write(ptr, index, p, size, -1));
      } else throw new Error('Unsupported SQLite parameter.');
      check(db, code);
    }

    function integer(value) {
      const n = Number(value);
      if (!Number.isSafeInteger(n)) throw new Error('SQLite integer exceeds the safe number range.');
      return n;
    }

    function column(ptr, i) {
      const type = sql.sqlite3_column_type(ptr, i);
      switch (type) {
        case 1: return integer(sql.sqlite3_column_int64(ptr, i));
        case 2: {
          const n = sql.sqlite3_column_double(ptr, i);
          if (!Number.isFinite(n)) throw new Error('SQLite result must be finite.');
          return n;
        }
        case 3:
        case 4: {
          const size = sql.sqlite3_column_bytes(ptr, i);
          // A UTF-16 code unit can occupy three bytes of UTF-8. Count the
          // actual code units after decoding, then check the JSON envelope.
          if (size > (type === 3 ? LIMIT * 3 : LIMIT)) throw new Error('SQLite result too large.');
          if (type === 3) return string(sql.sqlite3_column_text(ptr, i), size);
          const p = sql.sqlite3_column_blob(ptr, i);
          return Array.from(heap.subarray(p, p + size));
        }
        default: return null;
      }
    }

    function query(op, stmt, args) {
      const { db, ptr, names, positions } = stmt;
      if (!Array.isArray(args)) throw new Error('Expected SQLite arguments.');
      const named = args[0];
      try {
        if (named) {
          for (const key of Object.keys(named)) {
            const index = names.get(key);
            if (!index) throw new Error('Unknown or ambiguous SQLite parameter ' + key);
            bind(stmt, index, named[key]);
          }
        }
        if (args.length > positions.length + 1) throw new Error('Too many SQLite arguments.');
        for (let i = 1; i < args.length; ++i) bind(stmt, positions[i - 1], args[i]);

        let code, keys, size = 2;
        const rows = [];
        while ((code = sql.sqlite3_step(ptr)) === 100) { // SQLITE_ROW
          if (op === 'run') continue;
          keys ??= Array.from({ length: sql.sqlite3_column_count(ptr) },
            (_, i) => string(sql.sqlite3_column_name(ptr, i)));
          const row = Object.create(null);
          // Bound accumulation even for empty column names and values.
          // Check the exact encoded size after escaping in call().
          size += 3;
          for (let i = 0; i < keys.length; ++i) {
            const value = column(ptr, i);
            size += 4 + keys[i].length + (typeof value === 'string' || Array.isArray(value) ? value.length : 1);
            if (size > LIMIT) throw new Error('SQLite result too large.');
            row[keys[i]] = value;
          }
          if (op === 'get') return row;
          rows.push(row);
        }
        if (code !== 101) check(db, code); // SQLITE_DONE
        if (op === 'run') return {
          changes: sql.sqlite3_changes(db),
          lastInsertRowid: integer(sql.sqlite3_last_insert_rowid(db)),
        };
        return op === 'get' ? null : rows;
      } finally {
        sql.sqlite3_reset(ptr);
        sql.sqlite3_clear_bindings(ptr);
      }
    }

    function call([op, id, arg]) {
      ticks = 1000; // One million VM instructions per operation.
      if (op === 'open') return open();
      const db = databases.get(id);
      if (db) {
        if (op === 'close') return close(id, db);
        if (op === 'transaction') return !sql.sqlite3_get_autocommit(db);
        if (typeof arg !== 'string' || arg.includes('\0')) throw new Error('Expected SQL text.');
        if (op === 'exec') return exec(db, arg);
        if (op === 'prepare') return prepare(db, arg);
      }
      const stmt = statements.get(id);
      if (stmt) {
        if (op === 'finalize') {
          sql.sqlite3_finalize(stmt.ptr);
          statements.delete(id);
          return;
        }
        if (op === 'run' || op === 'all' || op === 'get') return query(op, stmt, arg);
      }
      throw new Error('Closed SQLite handle or invalid operation.');
    }
    return { call, closeAll() { for (const [id, db] of databases) close(id, db); } };
  }

  return {
    async prepare() {
      if (module) return;
      module = await loadModule('vendor/sqlite/sqlite3');
      for (const imp of WebAssembly.Module.imports(module)) {
        if (imp.module === 'wasi_snapshot_preview1') wasi[imp.name] = unavailable;
        if (imp.module === 'env' && imp.name.startsWith('_')) env[imp.name] = unavailableSyscall;
      }
    },
    call(text) {
      try {
        if (!module) throw new Error('Import node:sqlite to use SQLite.');
        if (typeof text !== 'string' || text.length > LIMIT) throw new Error('SQLite input too large.');
        session ??= createSession();
        const result = JSON.stringify([null, session.call(JSON.parse(text))]);
        if (result.length > LIMIT) throw new Error('SQLite result too large.');
        return result;
      } catch (error) {
        return JSON.stringify([String(error.message || error).slice(0, 1024)]);
      }
    },
    reset() {
      const old = session;
      session = undefined;
      old?.closeAll();
    },
  };
})();
