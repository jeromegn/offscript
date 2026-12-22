// Node 22.13+. Exercise the guest API and the worker's actual Wasm binary
// without a registry or server. The browser suite covers the guide end to end.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { gunzipSync } = require('node:zlib');

global.self = global;
let loads = 0;
global.loadModule = name => {
  assert.equal(name, 'vendor/sqlite/sqlite3');
  loads++;
  const file = path.join(__dirname, '..', 'site', name + '.wasm.gz');
  return WebAssembly.compile(gunzipSync(fs.readFileSync(file)));
};
require('../site/playground-sqlite.js');
global.__offscriptSQLite = offscriptSQLite.call;
const { DatabaseSync } = require('../site/playground-node/sqlite.js');

async function test() {
  await offscriptSQLite.prepare();
  const db = new DatabaseSync(':memory:');
  db.exec('CREATE TABLE notes (id INTEGER PRIMARY KEY, label TEXT, tag TEXT); BEGIN');
  assert.ok(db.isTransaction);
  const insert = db.prepare('INSERT INTO notes(label, tag) VALUES (:label, ?)');
  assert.deepEqual(insert.run({ label: 'Read docs' }, 'guide'), { changes: 1, lastInsertRowid: 1 });
  insert.run({ ':label': 'Run checks' }, 'guide');
  assert.throws(() => insert.run({ wrong: 'ignored' }), /Unknown/);
  assert.throws(() => insert.run({}, 1, 2), /Too many/);
  db.exec('COMMIT');
  assert.equal(db.isTransaction, false);
  const query = db.prepare('SELECT label FROM notes WHERE tag = ? ORDER BY id');
  assert.deepEqual(query.all('guide').map(row => row.label), ['Read docs', 'Run checks']);
  assert.equal(query.get(), undefined);
  assert.equal(db.prepare('SELECT ? AS value').get('abc\0é').value, 'abc\0é');
  const longText = '🍰'.repeat(25000);
  assert.equal(db.prepare('SELECT ? AS value').get(longText).value, longText);
  const blob = Uint8Array.of(0, 99, 0xff);
  assert.deepEqual(db.prepare('SELECT ? AS data').get(blob).data, blob);
  assert.equal(db.prepare('SELECT NULL AS value').get().value, null);
  assert.throws(() => db.prepare('SELECT :a, @a').get({ a: 1 }), /ambiguous/);

  const sql = db.createTagStore(1);
  const value = "'); DROP TABLE notes; --";
  sql.run`INSERT INTO notes(label) VALUES (${value})`;
  for (const label of ['Read docs', value]) {
    assert.equal(sql.get`SELECT label FROM notes WHERE label = ${label}`.label, label);
  }
  assert.equal(sql.size, 1);
  assert.equal(sql.get`SELECT COUNT(*) AS total FROM notes`.total, 3);
  sql.clear();
  assert.equal(sql.size, 0);

  assert.throws(() => new DatabaseSync('/work/example.db'), /:memory:/);
  assert.throws(() => new DatabaseSync(':memory:', { allowExtension: true }));
  assert.throws(() => db.exec("ATTACH ':memory:' AS tmp"), /attached databases/);
  assert.throws(() => db.exec("VACUUM INTO '/work/copy.db'"), /attached databases/);
  assert.throws(() => db.exec("SELECT load_extension('module')"), /no such function/);
  assert.throws(() => db.exec('WITH RECURSIVE t(n) AS (VALUES (1) UNION ALL SELECT n+1 FROM t) SELECT SUM(n) FROM t'), /interrupted/);
  assert.throws(() => db.prepare('SELECT zeroblob(60001)').get(), /result too large/);
  assert.throws(() => db.prepare('SELECT 9223372036854775807').get(), /safe number range/);
  assert.throws(() => db.prepare("WITH RECURSIVE t(i) AS (VALUES (1) UNION ALL SELECT i+1 FROM t WHERE i < 10000) SELECT '' AS '' FROM t").all(), /result too large/);
  assert.throws(() => db.prepare('SELECT ?').get('x'.repeat(60001)), /input too large/);
  assert.equal(query.get('guide').label, 'Read docs');
  db.close();
  assert.throws(() => query.get(), /Closed/);

  const databases = Array.from({ length: 8 }, () => new DatabaseSync(':memory:'));
  assert.throws(() => new DatabaseSync(':memory:'), /limit 8/);
  for (let i = 0; i < 128; i++) databases[0].prepare('SELECT 1');
  assert.throws(() => databases[0].prepare('SELECT 1'), /limit 128/);
  databases[0].close();
  databases[1].exec('CREATE TABLE private_data(id INTEGER)');
  // Leave the other handles open to verify per-execution cleanup.
  offscriptSQLite.reset();
  await offscriptSQLite.prepare();
  assert.equal(loads, 1);
  const fresh = new DatabaseSync(':memory:');
  assert.throws(() => fresh.exec('SELECT * FROM private_data'), /no such table/);
  assert.equal(fresh.prepare('SELECT sqlite_version() AS v').get().v, '3.55.0');
  fresh.close();
  offscriptSQLite.reset();
  console.log('Playground SQLite passed.');
}

test().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
