// See docs/playground.md. Serve the checked-in files through Playwright's
// request interception so the worker and Wasm run in an actual browser.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require('playwright-core');

async function test(browser) {
  const page = await browser.newPage({ reducedMotion: 'reduce' });
  const errors = [];
  const compiler = 'offscript-compiler.wasm.gz';
  const runtime = 'offscript-runtime.wasm.gz';
  const files = new Map([
    ['index.html', 'text/html; charset=utf-8'],
    ['docs/index.html', 'text/html; charset=utf-8'],
    ['docs/docs.css', 'text/css'],
    ['docs/search.js', 'text/javascript'],
    ['docs/docs.js', 'text/javascript'],
    ['highlight.js', 'text/javascript'],
    ['favicon.svg', 'image/svg+xml'],
    ['wordmark.svg', 'image/svg+xml'],
    ['install.sh', 'text/plain'],
    ['base.css', 'text/css'],
    ['site.js', 'text/javascript'],
    ['playground.js', 'text/javascript'],
    ['playground-worker.js', 'text/javascript'],
    [compiler, 'application/gzip'],
    [runtime, 'application/gzip']
  ]);
  const guides = fs.readdirSync(path.join(__dirname, '..', 'docs', 'guides'))
    .filter(file => file.endsWith('.html')).map(file => file.slice(0, -5));
  for (const name of guides) files.set('docs/' + name + '/index.html', 'text/html; charset=utf-8');
  const downloads = [];
  // Observe the interpreter's own entry counter, including recursive calls.
  await page.addInitScript(() => {
    window.Worker = class extends Worker {
      constructor(...args) {
        super(...args);
        this.addEventListener('message', ({ data }) => {
          if (data.type === 'result') window.tier0Entries = data.entries;
        });
      }
    };
  });
  page.on('pageerror', error => errors.push(error.message));
  await page.route('**/*', route => {
    const req = route.request();
    const url = new URL(req.url());
    const file = url.pathname.slice(1) + (url.pathname.endsWith('/') ? 'index.html' : '');
    if (url.origin !== 'https://offscript.test' || !files.has(file) ||
        req.method() !== 'GET' || url.search) {
      errors.push('Unexpected request ' + req.url());
      return route.abort();
    }
    if (file === compiler || file === runtime) downloads.push(file);
    return route.fulfill({
      path: path.join(__dirname, '..', 'site', file),
      contentType: files.get(file)
    });
  });

  await page.goto('https://offscript.test/');
  const install = 'curl -fsSL https://offscript.run/install.sh | sh';
  assert.equal(await page.textContent('#cmd-install'), install);
  await page.click('.nav a[href="docs/"]');
  await page.waitForURL('https://offscript.test/docs/');
  const docs = 'https://offscript.test/docs/';
  const listed = await page.locator('.collection a').evaluateAll(links =>
    links.map(link => link.getAttribute('href').slice(0, -1)).sort());
  assert.deepEqual(listed, guides.sort());
  await page.keyboard.press('/');
  assert.ok(await page.locator('#search').evaluate(el => document.activeElement === el));
  await page.fill('#search', 'no-result-xyz');
  assert.match(await page.textContent('#results'), /No matches/);
  await page.fill('#search', 'sqlite');
  await page.keyboard.press('Enter');
  await page.waitForURL(docs + 'sqlite/');
  assert.equal(await page.textContent('.browse [aria-current]'), 'Query SQLite');
  await page.keyboard.press('Tab');
  await page.keyboard.press('Enter');
  assert.equal(await page.evaluate(() => document.activeElement.id), 'guide');
  await page.fill('#search', '--timeout-ms');
  assert.ok(await page.isVisible('#results a[href="../workers/"]'));
  await page.keyboard.press('ArrowDown');
  assert.ok(await page.locator('#results a').nth(1).getAttribute('aria-current'));
  await page.keyboard.press('Escape');
  assert.ok(await page.isHidden('#results'));
  await page.click('.browse a[href="../install/"]');
  await page.waitForURL(docs + 'install/');
  assert.equal((await page.textContent('.body pre code')).split('\n')[0], install);
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], {origin: new URL(docs).origin});
  await page.locator('.body .copy').first().click();
  assert.equal(await page.evaluate(() => navigator.clipboard.readText()),
    await page.textContent('.body pre code'));
  const url = await page.evaluate(() => document.querySelector('#offline + p a[download]').href);
  assert.equal(url, 'https://offscript.test/install.sh');
  assert.equal(await page.evaluate(url => fetch(url).then(r => r.text()), url),
    fs.readFileSync(path.join(__dirname, 'install.sh'), 'utf8'));
  await page.click('.pager [rel=next]');
  await page.waitForURL(docs + 'run/');
  assert.ok(await page.isVisible('.body pre code .k'));
  await page.click('#theme');
  await page.goto(docs + '#offline');
  await page.waitForURL(docs + 'install/#offline');
  assert.equal(await page.getAttribute('html', 'data-theme'), 'dark');
  await page.click('#theme');
  await page.setViewportSize({width: 390, height: 844});
  await page.click('.browse summary');
  await page.click('.browse a[href="../serve/"]');
  await page.waitForURL(docs + 'serve/');
  assert.ok(await page.isHidden('.browse nav'));
  for (const slug of ['', 'environment/', 'compile-server/', 'tenants/']) {
    await page.goto(docs + slug);
    for (const width of [320, 390, 850, 851, 1101, 1440]) {
      await page.setViewportSize({width, height: 900});
      assert.equal(await page.evaluate(() => document.body.scrollWidth), width, slug);
    }
  }
  await page.click('.foot-nav a[href="../../#playground"]');
  await page.waitForURL('https://offscript.test/#playground');
  const editor = page.locator('#pg-code');
  const original = await editor.inputValue();
  await editor.fill('a'.repeat(16385));
  await page.click('#pg-run');
  assert.equal(await page.textContent('#pg-status'), 'Script too long');
  assert.equal((await page.inputValue('#pg-code')).length, 16385);
  await editor.fill(original);
  assert.deepEqual(downloads, []);
  const tokenColours = () => page.evaluate(() => ['c', 'k', 's', 't', 'n'].map(cls =>
    getComputedStyle(document.querySelector('#pg-hl .' + cls)).color));
  const light = await tokenColours();
  assert.equal(new Set(light).size, 5);
  await page.click('#theme');
  const dark = await tokenColours();
  assert.equal(new Set(dark).size, 5);
  assert.notDeepEqual(dark, light);
  await page.click('#theme');
  await editor.fill('const tag: string = "<b>text</b>";');
  await editor.press('End');
  await editor.press('Tab');
  assert.ok((await editor.inputValue()).endsWith('  '));
  assert.equal(await page.textContent('#pg-hl'), await editor.inputValue() + '\n');
  assert.equal(await page.locator('#pg-hl b').count(), 0);
  await editor.press('Escape');
  await editor.press('Tab');
  assert.equal(await editor.evaluate(el => document.activeElement === el), false);
  const draft = await editor.inputValue();
  await page.selectOption('#pg-sample', '1');
  await page.selectOption('#pg-sample', '0');
  assert.equal(await editor.inputValue(), draft);
  await editor.fill(original);
  for (const width of [320, 390, 780, 820, 1041, 1440]) {
    await page.setViewportSize({ width, height: 900 });
    assert.equal(await page.evaluate(() => document.body.scrollWidth), width);
    assert.equal(await page.isVisible('#pg-lines'), width > 640);
    assert.deepEqual(await editor.boundingBox(), await page.locator('#pg-hl').boundingBox());
  }

  async function run(expected, state = 'ok') {
    await page.click('#pg-run');
    await page.waitForSelector('#playground:not([data-state=run])');
    const output = await page.textContent('#pg-out');
    assert.equal(await page.getAttribute('#playground', 'data-state'), state,
      output || await page.textContent('#pg-msg'));
    assert.match(output, expected);
  }

  const samples = [/6 \* 7 = 42/, /Sum: 445/, /111 steps/, /fib\(20\) = 6765/, /rect: area 12.00/];
  assert.equal(await page.locator('#pg-sample option').count(), samples.length);
  for (const [i, expected] of samples.entries()) {
    await page.selectOption('#pg-sample', String(i));
    assert.equal(await page.textContent('#pg-hl'), await editor.inputValue() + '\n');
    const rows = (await editor.inputValue()).split('\n').length;
    assert.equal(await page.textContent('#pg-lines'), Array.from({ length: rows }, (_, i) => i + 1).join('\n'));
    assert.ok(await page.locator('#pg-hl .t').count());
    await run(expected);
    assert.match(await page.textContent('#pg-status'), /^Tier 0/);
    if (i === 3) assert.ok(await page.evaluate(() => window.tier0Entries > 20000));
  }
  // The gutter, highlighting and caret share one scroll container.
  await editor.press('Control+End');
  await editor.press('Enter');
  await editor.pressSequentially('// ' + 'x'.repeat(95));
  await page.waitForFunction(() => {
    const wrap = document.querySelector('#pg-edw');
    return wrap.scrollTop > 0 && wrap.scrollLeft > 0;
  });
  assert.deepEqual(await editor.boundingBox(), await page.locator('#pg-hl').boundingBox());
  for (const [source, expected, state] of [
    ['const bad = ;', /Expression expected/, 'err'],
    ['console.log("should not run"); const n: number = "oops";', /not assignable.*number.*line 1/, 'err'],
    ['const o = {sku: 7, "🍓": 3}; console.log(JSON.stringify(o), Object.keys(o).join())',
      /\{"sku":7,"🍓":3\} sku,🍓/],
    ['console.log(/ab/.test("abc"), "e\\u0301".normalize())', /true é/],
    ['const v = {num: 6}; console.log(v["num"])', /^6/],
    ['enum Color { Red, Green } console.log(Color.Red, Color.Green)', /^0 1/],
    ['Promise.resolve(42).then(console.log)', /42/],
    ['throw new Error("oops")', /oops/, 'err'],
    ['console.log("a".repeat(70000))', /64 KiB/, 'err'],
    ['console.log(new Intl.NumberFormat().format(12))', /CLI/, 'err'],
    ['console.log("🚀 <b>text</b>")', /🚀 <b>text<\/b>/],
    ['const key = {}; console.log(new WeakMap([[key, 42]]).get(key))', /42/],
    ['console.log((function a() { return "β"; }).toString())', /function a\(\) { return "β"; }/]
  ]) {
    await page.fill('#pg-code', source);
    await run(expected, state);
    assert.doesNotMatch(await page.textContent('#pg-out'), /should not run/);
    assert.equal(await page.locator('#pg-out b').count(), 0);
  }

  await page.fill('#pg-code', 'while (true) {}');
  await page.locator('#pg-code').press('Control+Enter');
  await page.waitForFunction(() => document.querySelector('#pg-status').textContent.startsWith('Running Tier 0'));
  await page.click('#pg-stop');
  assert.equal(await page.getAttribute('#playground', 'data-state'), 'idle');
  await editor.press('Control+a');
  await editor.press('Backspace');
  assert.equal(await editor.inputValue(), '');
  await page.selectOption('#pg-sample', '0');
  await run(samples[0]);
  assert.deepEqual(downloads.sort(), [compiler, runtime]);

  // Freeze the worker on a pending download, then advance the UI deadline.
  await page.reload();
  await page.route('**/' + compiler, () => {});
  await page.clock.install();
  await page.click('#pg-run');
  await page.clock.fastForward(30001);
  assert.equal(await page.textContent('#pg-status'), 'Timed out');
  assert.equal(await page.isEnabled('#pg-run'), true);
  assert.deepEqual(errors, []);
}

(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM });
  try {
    await test(browser);
    console.log('Docs and playground passed in Chromium ' + browser.version());
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
