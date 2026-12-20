// See docs/playground.md. Serve the checked-in files through Playwright's
// request interception so the worker and Wasm run in an actual browser.
const assert = require('node:assert/strict');
const path = require('node:path');
const { chromium } = require('playwright-core');

async function test(browser) {
  const page = await browser.newPage({ reducedMotion: 'reduce' });
  const errors = [];
  const compiler = 'offscript-compiler.wasm.gz';
  const files = new Map([
    ['index.html', 'text/html; charset=utf-8'],
    ['playground.js', 'text/javascript'],
    ['playground-worker.js', 'text/javascript'],
    [compiler, 'application/gzip']
  ]);
  let downloads = 0;
  page.on('pageerror', error => errors.push(error.message));
  await page.route('**/*', route => {
    const req = route.request();
    const url = new URL(req.url());
    const file = url.pathname.slice(1) || 'index.html';
    if (url.origin !== 'https://offscript.test' || !files.has(file) ||
        req.method() !== 'GET' || url.search) {
      errors.push('Unexpected request ' + req.url());
      return route.abort();
    }
    if (file === compiler) downloads++;
    return route.fulfill({
      path: path.join(__dirname, '..', 'site', file),
      contentType: files.get(file)
    });
  });

  await page.goto('https://offscript.test/');
  await page.fill('#pg-code', 'a'.repeat(16385));
  await page.click('#pg-run');
  assert.equal(await page.textContent('#pg-status'), 'Script too long');
  assert.equal((await page.inputValue('#pg-code')).length, 16385);
  await page.click('#pg-reset');
  assert.equal(downloads, 0);
  for (const width of [320, 390, 780, 820, 1041, 1440]) {
    await page.setViewportSize({ width, height: 900 });
    assert.equal(await page.evaluate(() => document.body.scrollWidth), width);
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
    await run(expected);
  }
  for (const [source, expected, state] of [
    ['const bad = ;', /Unexpected token/, 'err'],
    ['throw new Error("oops")', /oops/, 'err'],
    ['console.log("a".repeat(70000))', /64 KiB/, 'err'],
    ['console.log(new Intl.NumberFormat().format(12))', /CLI/, 'err'],
    ['console.log("🚀 <b>text</b>")', /🚀 <b>text<\/b>/],
    ['const key = {}; console.log(new WeakMap([[key, 42]]).get(key))', /42/],
    ['console.log((function a() { return "β"; }).toString())', /function a\(\) { return "β"; }/]
  ]) {
    await page.fill('#pg-code', source);
    await run(expected, state);
  }
  assert.equal(await page.locator('#pg-out b').count(), 0);

  await page.fill('#pg-code', 'while (true) {}');
  await page.locator('#pg-code').press('Control+Enter');
  await page.waitForFunction(() => document.querySelector('#pg-status').textContent.startsWith('Running Wasm'));
  await page.click('#pg-stop');
  assert.equal(await page.getAttribute('#playground', 'data-state'), 'idle');
  await page.click('#pg-reset');
  await run(samples.at(-1));
  assert.equal(downloads, 1);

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
    console.log('Playground passed in Chromium ' + browser.version());
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
