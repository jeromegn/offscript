// Called by test-playground.cjs with the real worker and routed static assets.
// Only the opt-in live cases contact npm.
const assert = require('node:assert/strict');

exports.testProjectEditor = async function testProjectEditor(page, live) {
  const editor = page.locator('#pg-code');
  const sample = i => page.selectOption('#pg-sample', String(i));
  const run = async (button = '#pg-run', expected = 'ok') => {
    await page.click(button);
    await page.waitForSelector('#playground:not([data-state="run"])', {timeout: 32000});
    assert.equal(await page.getAttribute('#playground', 'data-state'), expected,
      await page.textContent('#pg-out') || await page.textContent('#pg-msg'));
  };
  const narrow = async () => {
    await page.setViewportSize({width: 320, height: 800});
    assert.deepEqual(await page.evaluate(() => Array.from(document.querySelectorAll(
      'body, .pg-tool-row, .pg-ph, .pg-pick, .pg-filebar, .pg-send'
    )).filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className)), []);
    assert.deepEqual(await editor.boundingBox(), await page.locator('#pg-hl').boundingBox());
    await page.setViewportSize({width: 1200, height: 840});
  };

  await sample(5);
  await run();
  assert.match(await page.textContent('#pg-out'), /\$12\.50/);
  await page.selectOption('#pg-files', 'lib/format.ts');
  await editor.fill('export function currency(cents: number) { return cents + "¢"; }');
  await run();
  assert.match(await page.textContent('#pg-out'), /1250¢/);
  await page.click('#pg-new');
  const newPath = 'lib/another-entry-file-with-a-long-name.ts';
  await page.fill('#pg-filename', newPath);
  await page.click('#pg-create');
  assert.equal(await page.inputValue('#pg-files'), newPath);
  await editor.fill('console.log("new entry")');
  await page.selectOption('#pg-entry', newPath);
  await narrow();
  await run();
  assert.match(await page.textContent('#pg-out'), /new entry/);
  page.once('dialog', dialog => dialog.accept());
  await page.click('#pg-remove');
  assert.equal(await page.inputValue('#pg-entry'), 'main.ts');
  assert.equal(await page.locator('#pg-files option').count(), 2);

  await sample(6);
  await run();
  assert.match(await page.textContent('#pg-out'), /Design has 3 tasks/);
  assert.match(await page.textContent('#pg-changes'), /summary\.txt.*Design icon/);
  await page.click('#pg-args');
  await page.fill('#pg-env', 'TEAM=Product');
  await page.selectOption('#pg-files', 'tasks.json');
  await editor.fill('["<b>Plain text</b>"]');
  await narrow();
  await run();
  assert.match(await page.textContent('#pg-out'), /Product has 1/);
  assert.match(await page.textContent('#pg-changes'), /<b>Plain text<\/b>/);
  assert.equal(await page.locator('#pg-changes b').count(), 0);

  await sample(8);
  await narrow();
  await run('#pg-send');
  assert.equal(await page.textContent('#pg-http-status'), 'HTTP 200');
  assert.match(await page.textContent('#pg-http-headers'), /content-type: application\/json/i);
  assert.deepEqual(JSON.parse(await page.textContent('#pg-http-body')), {hello: 'Ada'});
  await page.fill('#pg-body', '{"name":"Mina"}');
  await run('#pg-send');
  assert.deepEqual(JSON.parse(await page.textContent('#pg-http-body')), {hello: 'Mina'});
  await page.selectOption('#pg-method', 'GET');
  assert.ok(await page.isHidden('#pg-body'));
  await run('#pg-send');
  assert.equal(await page.textContent('#pg-http-status'), 'HTTP 405');
  await page.fill('#pg-url', '/missing');
  await run('#pg-send');
  assert.equal(await page.textContent('#pg-http-status'), 'HTTP 404');
  await page.fill('#pg-headers', 'invalid');
  await run('#pg-send', 'err');
  assert.ok(await page.isHidden('#pg-response'));
  assert.match(await page.textContent('#pg-out'), /header/);
  await sample(5);
  await run();
  assert.match(await page.textContent('#pg-out'), /1250¢/);

  if (!live) return;
  await sample(7);
  await page.click('#pg-npm');
  assert.equal(await page.inputValue('#pg-deps'), 'slugify@1.6.6');
  await run();
  assert.match(await page.textContent('#pg-out'), /a-cafe-in-montreal/);
  assert.match(await page.textContent('#pg-lock'), /slugify@1\.6\.6/);
  await sample(9);
  await run('#pg-send');
  assert.deepEqual(JSON.parse(await page.textContent('#pg-http-body')), {id: '42', active: true});
  await sample(10);
  await run('#pg-send');
  assert.equal(await page.textContent('#pg-http-body'), '<h1>Hello, Offscript</h1>');
  assert.equal(await page.locator('#pg-http-body h1').count(), 0);
};
