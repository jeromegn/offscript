// Fast contract tests for the guest adapters with Node 22.13+. The browser
// integration suite runs the examples through the Tier 0 project interpreter.
const assert = require('node:assert/strict');
const hostPath = require('node:path').posix;
const { setup, changes } = require('../site/playground-node/index.js');
const { Buffer } = require('../site/playground-node/buffer.js');
const { createHash } = require('../site/playground-node/crypto.js');
const { parseArgs } = require('../site/playground-node/util.js');
const { fileURLToPath, pathToFileURL } = require('../site/playground-node/url.js');
const path = require('../site/playground-node/path.js');
const fs = require('../site/playground-node/fs.js');
const promises = require('../site/playground-node/fs/promises.js');

async function test() {
  setup({
    entry: 'files.ts',
    files: { 'tasks.json': '["parse","check","compile"]', 'nested/input.txt': 'hello' },
    env: { APP_ENV: 'staging' },
    argv: ['--name', 'Ada', '--loud', 'check', 'deploy'],
  });
  assert.equal(process.cwd(), '/work');
  assert.equal(process.argv[1], '/work/files.ts');
  assert.equal(process.env.APP_ENV, 'staging');
  assert.equal(process.env.PATH, undefined);
  const opts = {name: {type: 'string', short: 'n'}, loud: {type: 'boolean', short: 'l'}};
  const {values, positionals} = parseArgs({options: opts, allowPositionals: true});
  assert.deepEqual({...values}, {name: 'Ada', loud: true});
  assert.deepEqual(positionals, ['check', 'deploy']);
  assert.equal(parseArgs({args: ['-lnAda'], options: opts}).values.name, 'Ada');
  assert.throws(() => parseArgs({args: ['--unknown']}), {code: 'ERR_PARSE_ARGS_UNKNOWN_OPTION'});
  for (const name of ['dir/file.txt', '/', 'a/b/../../..', 'foo//bar', 'foo/.bashrc', 'a//', '../é/c']) {
    for (const fn of ['normalize', 'dirname', 'basename', 'extname', 'parse']) {
      assert.deepEqual(path[fn](name), hostPath[fn](name));
    }
    assert.equal(path.resolve(name), hostPath.resolve('/work', name));
  }
  assert.equal(path.relative('/work/data', '/work/out/file'), '../out/file');
  assert.equal(fileURLToPath(pathToFileURL('a b#c?%.txt')), '/work/a b#c?%.txt');
  assert.throws(() => fileURLToPath('https://example.org/'));
  assert.throws(() => fileURLToPath('file:///work/foo%2Fbar'));

  const digest = createHash('sha256').update('off').update('script').digest();
  assert.equal(hostBuffer.from(digest).toString('hex').slice(0, 12), 'c12b310eda33');
  assert.throws(() => createHash('md5'), /SHA-256/);
  // Offscript exposes the typed array codecs. Node 24 needs --js-base-64.
  if (Uint8Array.prototype.toHex) {
    assert.equal(Buffer.from('ok').toString('hex'), '6f6b');
    for (const codec of ['hex', 'base64', 'base64url']) {
      const bytes = Buffer.from('Hello 🍕');
      assert.equal(Buffer.from(bytes.toString(codec), codec).toString(), 'Hello 🍕');
    }
  }

  const input = JSON.parse(await promises.readFile('tasks.json', 'utf8'));
  assert.equal(await promises.mkdir('out', {recursive: true}), '/work/out');
  await promises.writeFile('out/summary.txt', input.join(', '));
  const file = pathToFileURL('out/summary.txt');
  assert.deepEqual(await promises.readFile(file), Buffer.from('parse, check, compile'));
  assert.equal((await promises.stat(file)).size, 21);
  assert.deepEqual(await promises.readdir('.'), ['nested', 'out', 'tasks.json']);
  assert.equal((await promises.readdir('.', {withFileTypes: true}))[0].isDirectory(), true);
  assert.equal(fs.readFileSync('nested/../nested/input.txt', {encoding: 'utf8'}), 'hello');
  assert.throws(() => fs.readFileSync('../outside'), {code: 'EACCES'});
  assert.throws(() => fs.readFileSync('/etc/passwd'), {code: 'EACCES'});
  assert.throws(() => fs.writeFileSync('out/../../bad', 'x'), {code: 'EACCES'});
  assert.throws(() => fs.writeFileSync('missing/file', 'x'), {code: 'ENOENT'});
  assert.throws(() => fs.writeFileSync(file, 'x', {flag: 'wx'}), {code: 'EEXIST'});
  assert.throws(() => fs.writeFileSync('out', 'x'), {code: 'EISDIR'});
  await assert.rejects(promises.readFile('missing'), {code: 'ENOENT'});
  await assert.rejects(promises.mkdir('tasks.json/dir'), {code: 'ENOTDIR'});
  assert.equal(fs.existsSync('missing'), false);
  assert.equal(fs.existsSync('tasks.json'), true);
  await new Promise((resolve, reject) => {
    let sync = true;
    fs.readFile(file, 'utf8', (err, value) => {
      if (err) return reject(err);
      assert.equal(sync, false);
      assert.equal(value, 'parse, check, compile');
      resolve();
    });
    sync = false;
  });

  const data = Buffer.from('abcdefg');
  fs.writeFileSync('trip', data.slice(1, 5));
  data.fill(0);
  fs.readFileSync('trip').fill(0);
  assert.equal(fs.readFileSync('trip', 'utf8'), 'bcde');
  fs.appendFileSync('trip', '!');
  fs.copyFileSync('trip', 'copy');
  for (let i = 0; i < 1024; ++i) fs.appendFileSync('copy', 'é');
  assert.equal(fs.readFileSync('copy', 'utf8'), 'bcde!' + 'é'.repeat(1024));
  assert.equal(fs.readFileSync('trip', 'utf8'), 'bcde!');
  fs.unlinkSync('copy');
  fs.renameSync('trip', 'renamed');
  fs.unlinkSync('tasks.json');
  fs.rmSync('out', {recursive: true});
  assert.deepEqual({...changes()}, { 'tasks.json': null, renamed: 'bcde!' });
  assert.throws(() => fs.writeFileSync('large', 'é'.repeat(32768)), {code: 'ENOSPC'});
  fs.unlinkSync('renamed');
  fs.writeFileSync('large', Buffer.alloc(65536));
  assert.throws(() => fs.appendFileSync('large', 'x'), {code: 'ENOSPC'});
  fs.renameSync('large', 'moved');
  assert.equal(fs.statSync('moved').size, 65536);
  fs.unlinkSync('moved');
  for (let i = 0; i < 127; ++i) fs.writeFileSync(String(i), '');
  assert.throws(() => fs.writeFileSync('overflow', ''), {code: 'ENOSPC'});
}

const hostProcess = process;
const hostBuffer = globalThis.Buffer;
test().finally(() => {
  globalThis.Buffer = hostBuffer;
  globalThis.process = hostProcess;
}).then(() => console.log('Node playground adapter passed.'), error => {
  console.error(error);
  hostProcess.exitCode = 1;
});
