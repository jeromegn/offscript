// Offline by default. Add --live to exercise real CORS, package downloads
// and reuse from IndexedDB with the registry blocked in a fresh worker.
const assert = require('node:assert/strict');
const {createHash} = require('node:crypto');
const path = require('node:path');
const {gzipSync} = require('node:zlib');
const {chromium} = require('playwright-core');

const registry = 'https://registry.npmjs.org';
const live = process.argv.includes('--live');
const worker = `
  importScripts('playground-packages.js');
  self.onmessage = async ({data}) => {
    try {
      const {files, lock} = await offscriptPackages.install(data);
      const again = await offscriptPackages.install(data, () => {throw Error('missed memory cache')});
      postMessage({lock, count: Object.keys(files).length, same: files === again.files,
        message: files['node_modules/@scope/example/index.js']});
    } catch (error) {
      postMessage({error: error.message});
    }
  };
`;

// Small regular npm tar files, no external tools or package installation.
function entry(name, body, type = '0') {
  const data = Buffer.from(body);
  const header = Buffer.alloc(512);
  header.write('package/' + name);
  header.write(data.length.toString(8).padStart(11, '0'), 124);
  header.fill(32, 148, 156);
  header.write(type, 156);
  header.write(header.reduce((sum, n) => sum + n, 0).toString(8).padStart(6, '0') + '\0 ', 148);
  return Buffer.concat([header, data, Buffer.alloc((-data.length) & 511)]);
}

function fixtures() {
  const responses = new Map();
  function add(name, version, fields = {}, extra) {
    const manifest = {name, version, ...fields};
    const tar = gzipSync(Buffer.concat([
      entry('package.json', JSON.stringify(manifest)),
      entry('index.js', 'export const answer = 42;'),
      entry('index.d.ts', 'export declare const answer: number;'),
      entry('index.js.map', '{}'),
      extra || Buffer.alloc(0), Buffer.alloc(1024)
    ]));
    const tarball = registry + '/' + name + '/-/fixture-' + version + '.tgz';
    const integrity = 'sha512-' + createHash('sha512').update(tar).digest('base64');
    manifest.dist = {tarball, integrity};
    const url = registry + '/' + name.replace('/', '%2F');
    responses.set(tarball, tar);
    responses.set(url + '/' + version, manifest);
    responses.set(url + '/latest', manifest);
    if (!responses.has(url)) responses.set(url, {versions: {}});
    responses.get(url).versions[version] = manifest;
    return manifest;
  }
  add('@scope/example', '1.2.3', {
    scripts: {install: 'exit 1'},
    dependencies: {nested: '^0.2.1', common: '^2.0.0'},
    peerDependencies: {peer: '>=10 || >= 11.0.0-0', unused: '*'},
    peerDependenciesMeta: {unused: {optional: true}}
  });
  add('peer', '10.29.8');
  add('nested', '0.2.1');
  add('nested', '0.2.3', {dependencies: {'@scope/example': '~1.2.0'}});
  add('nested', '0.3.0');
  add('common', '1.0.0');
  add('common', '2.1.0');
  add('traversal', '1.0.0', {}, entry('../outside.js', ''));
  add('symlink', '1.0.0', {}, entry('evil.js', '', '2'));
  add('native', '1.0.0', {}, entry('addon.node', 'binary'));
  add('bad-hash', '1.0.0').dist.integrity = 'sha512-broken';
  add('redirect', '1.0.0').dist.tarball = 'https://example.org/other.tgz';
  add('too-large', '1.0.0', {}, entry('huge.js', Buffer.alloc(16 * 1024 * 1024)));
  add('transitive', '1.0.0', {dependencies: {remote: 'git+https://example.org/other'}});
  return responses;
}

async function test(browser) {
  const page = await browser.newPage();
  const packages = live ? null : fixtures();
  const downloaded = [];
  let offline = false;
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.origin === 'https://offscript.test') {
      if (url.pathname === '/') return route.fulfill({contentType: 'text/html', body: '<title>test</title>'});
      if (url.pathname === '/worker.js') return route.fulfill({contentType: 'text/javascript', body: worker});
      if (url.pathname === '/playground-packages.js') return route.fulfill({
        contentType: 'text/javascript', path: path.join(__dirname, '../site/playground-packages.js')
      });
    }
    downloaded.push(url.href);
    if (offline || url.origin !== registry) return route.abort();
    if (live) return route.continue();
    const value = packages.get(url.href);
    return route.fulfill({
      status: value ? 200 : 404,
      headers: {'access-control-allow-origin': '*'},
      body: Buffer.isBuffer(value) ? value : JSON.stringify(value || {})
    });
  });
  await page.goto('https://offscript.test/');
  const install = deps => page.evaluate(input => new Promise((resolve, reject) => {
    const instance = new Worker('/worker.js');
    instance.onmessage = ({data}) => { instance.terminate(); resolve(data); };
    instance.onerror = event => { instance.terminate(); reject(new Error(event.message)); };
    instance.postMessage(input);
  }), deps);

  const expected = live ? {
    hono: '4.13.24', preact: '10.29.8', 'preact-render-to-string': '6.8.3',
    zod: '4.1.12', 'is-odd': '3.0.1', 'is-number': '6.0.0'
  } : {
    '@scope/example': '1.2.3', peer: '10.29.8', nested: '0.2.3', common: '1.0.0',
    'node_modules/@scope/example/node_modules/common': '2.1.0'
  };
  const deps = live ? {...expected} : {'@scope/example': '', peer: '10.29.8', common: '1.0.0'};
  delete deps['is-number']; // Transitive dependency of is-odd
  const first = await install(deps);
  assert.equal(first.error, undefined);
  assert.deepEqual(first.lock, expected);
  if (!live) {
    assert.equal(first.count, 10);
    assert.equal(first.message, 'export const answer = 42;');
  }
  assert.equal(downloaded.length, Object.keys(expected).length * 2);
  offline = true;
  downloaded.length = 0;
  const second = await install(deps);
  assert.deepEqual(second, first);
  assert.deepEqual(downloaded, []);
  if (live) return;
  assert.equal(first.same, true);
  assert.deepEqual(await install({...deps, '@scope/example': '1.2.3'}), first);
  assert.deepEqual(downloaded, []);
  offline = false;

  for (const [name, reason] of [
    ['traversal', /Invalid npm archive path/], ['symlink', /Unsupported npm tar/],
    ['bad-hash', /Integrity/], ['remote/other', /Unsupported npm dependency/],
    ['../outside', /Unsupported npm dependency/], ['missing', /404/],
    ['redirect', /public npm archive/], ['transitive', /Unsupported npm dependency/],
    ['too-large', /exceeds/]
  ]) assert.match((await install({[name]: 'latest'})).error, reason, name);
  assert.equal((await install({native: 'latest'})).count, 2);
  assert.ok(downloaded.every(url => url.startsWith(registry + '/')));
}

(async () => {
  const browser = await chromium.launch({executablePath: process.env.CHROMIUM});
  try {
    await test(browser);
    console.log('Playground packages passed in Chromium ' + browser.version() + (live ? ' (live npm)' : ''));
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
