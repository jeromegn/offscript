// See docs/playground.md. Serve the checked-in files through Playwright's
// request interception so the worker and Wasm run in an actual browser.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require('playwright-core');
const { testProjectEditor } = require('./test-project-editor.cjs');
const live = process.argv.includes('--live');

async function test(browser) {
  const page = await browser.newPage({ reducedMotion: 'reduce' });
  const errors = [];
  const compiler = 'offscript-compiler.wasm.gz';
  const runtime = 'offscript-runtime.wasm.gz';
  const files = new Map([
    ['index.html', 'text/html; charset=utf-8'],
    ['playground/index.html', 'text/html; charset=utf-8'],
    ['playground.css', 'text/css'],
    ['runner.js', 'text/javascript'],
    ['docs/index.html', 'text/html; charset=utf-8'],
    ['docs/tenants/index.html', 'text/html; charset=utf-8'],
    ['docs/docs.css', 'text/css'],
    ['docs/search.js', 'text/javascript'],
    ['docs/docs.js', 'text/javascript'],
    ['highlight.js', 'text/javascript'],
    ['favicon.svg', 'image/svg+xml'],
    ['wordmark.svg', 'image/svg+xml'],
    ['discord.svg', 'image/svg+xml'],
    ['install.sh', 'text/plain'],
    ['base.css', 'text/css'],
    ['site.js', 'text/javascript'],
    ['playground.js', 'text/javascript'],
    ['playground-worker.js', 'text/javascript'],
    ['project-editor.js', 'text/javascript'],
    ['playground-project.js', 'text/javascript'],
    ['playground-packages.js', 'text/javascript'],
    ['playground-sqlite.js', 'text/javascript'],
    ['offscript-project.wasm.gz', 'application/gzip'],
    ['offscript-codec.wasm.gz', 'application/gzip'],
    ['vendor/esbuild/browser.min.js', 'text/javascript'],
    ['vendor/esbuild/esbuild.wasm.gz', 'application/gzip'],
    ['vendor/sqlite/sqlite3.wasm.gz', 'application/gzip'],
    [compiler, 'application/gzip'],
    [runtime, 'application/gzip']
  ]);
  for (const name of ['playground-node', 'playground-http']) {
    for (const file of fs.readdirSync(path.join(__dirname, '..', 'site', name), {recursive:true})) {
      if (file.endsWith('.js')) files.set(name + '/' + file, 'text/javascript');
    }
  }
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
          if (data.type === 'result') {
            window.tier0Entries = data.entries;
            window.timing = data.timing;
          }
        });
      }
    };
  });
  page.on('pageerror', error => errors.push(error.message));
  const serveAsset = route => {
    const req = route.request();
    const url = new URL(req.url());
    if (live && url.origin === 'https://registry.npmjs.org' && req.method() === 'GET') {
      return route.continue();
    }
    const file = url.pathname.slice(1) + (url.pathname.endsWith('/') ? 'index.html' : '');
    const edit = file === 'playground/index.html' &&
      (url.search === '?edit=1' || url.searchParams.has('example'));
    const versioned = /\.(?:js|css)$/.test(file) && /^\?v=[a-f0-9]{12}$/.test(url.search);
    if (url.origin !== 'https://offscript.test' || !files.has(file) ||
        req.method() !== 'GET' || (url.search && !edit && !versioned)) {
      errors.push('Unexpected request ' + req.url());
      return route.abort();
    }
    if (file.endsWith('.wasm.gz')) downloads.push(file);
    return route.fulfill({
      path: path.join(__dirname, '..', 'site', file),
      contentType: files.get(file)
    });
  };
  await page.route('**/*', serveAsset);

  await page.emulateMedia({colorScheme: 'dark'});
  await page.goto('https://offscript.test/');
  assert.equal(await page.getAttribute('html', 'data-theme'), 'dark');
  await page.emulateMedia({colorScheme: 'light'});
  await page.waitForSelector('html[data-theme=light]');
  await page.click('#theme');
  await page.emulateMedia({colorScheme: 'dark'});
  await page.emulateMedia({colorScheme: 'light'});
  await page.reload();
  assert.equal(await page.getAttribute('html', 'data-theme'), 'dark');
  await page.click('#theme', {modifiers: ['Shift']});
  assert.equal(await page.getAttribute('html', 'data-theme'), 'light');
  const install = 'curl -fsSL https://offscript.run/install.sh | sh';
  assert.equal(await page.textContent('#cmd-install'), install);
  const docs = 'https://offscript.test/docs/';
  async function checkHeaderActions() {
    const discord = await page.locator('.mast .discord').boundingBox();
    const theme = await page.locator('#theme').boundingBox();
    assert.ok(discord.x + discord.width <= theme.x, 'Discord and theme controls must stay side by side');
    assert.equal(discord.y + discord.height / 2, theme.y + theme.height / 2);
  }
  async function checkHeaderLinks() {
    // An unversioned URL can reuse the stylesheet from before Discord was added.
    assert.equal(await page.locator('link[href*="base.css?v="]').count(), 1);
    await checkHeaderActions();
    const rust = page.locator('.nav').getByRole('link', {name: 'Rust SDK', exact: true});
    assert.equal(await rust.evaluate(a => a.href), docs + 'rust/');
    const discord = page.getByRole('link', {name: 'Join Offscript on Discord', exact: true});
    assert.equal(await discord.getAttribute('href'), 'https://discord.gg/GY7BvADQ58');
    await discord.locator('img').evaluate(img => img.decode());
  }
  await checkHeaderLinks();
  // The homepage shows recorded compiler results. The interpreter in the
  // playground can't measure the effect of enabling native type hints.
  const hints = page.locator('#typescript');
  assert.match(await hints.innerText(), /--no-type-hints/);
  assert.equal(await hints.locator('#sample-ts').textContent(),
    fs.readFileSync(path.join(__dirname, '..', 'bench/type-hints/sample.ts'), 'utf8').trimEnd());
  assert.ok(await hints.locator('#sample-ts .k').count());
  assert.equal(await hints.locator('a[href*="playground"]').count(), 0);
  assert.ok(await hints.locator('a[href*="/bench/type-hints"]').count());
  const comparison = page.locator('#alternatives');
  const destinations = comparison.locator('a[href^="https://"]');
  assert.equal(await destinations.count(), 4);
  for (const link of await destinations.all()) {
    assert.equal(await link.getAttribute('target'), '_blank');
    assert.match(await link.getAttribute('rel'), /\bnoopener\b/);
  }
  await page.click('.nav a[href="docs/"]');
  await page.waitForURL('https://offscript.test/docs/');
  await checkHeaderLinks();
  // Check the layout while the parser is waiting for the search index and again
  // after all enhancements have loaded. A final-position check misses the flash.
  async function followGuide(slug, checkLayout) {
    let resume;
    const pending = new Promise(resolve => { resume = resolve; });
    await page.route('**/docs/search.js', async route => {
      await pending;
      await route.fallback();
    }, { times: 1 });
    try {
      await page.locator(`.browse a[href="../${slug}/"]`).click({ noWaitAfter: true });
      await page.waitForURL(docs + slug + '/', { waitUntil: 'commit' });
      await page.locator('script[src="../search.js"]').waitFor({ state: 'attached' });
      await checkLayout();
    } finally {
      resume();
    }
    await page.waitForLoadState();
    await checkLayout();
  }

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
  await page.setViewportSize({width: 1024, height: 768});
  const searchY = (await page.locator('#search').boundingBox()).y;
  await page.evaluate(() => new Promise(resolve => {
    window.scrollTo(0, document.documentElement.scrollHeight);
    requestAnimationFrame(resolve);
  }));
  const target = page.locator('.browse a[href="../benchmarks/"]');
  await target.evaluate(a => {
    const nav = a.closest('.browse');
    nav.scrollTop += a.getBoundingClientRect().top - nav.getBoundingClientRect().top - 100;
  });
  const before = await target.boundingBox();
  assert.equal((await page.locator('#search').boundingBox()).y, searchY);
  await followGuide('benchmarks', async () => {
    const after = await page.locator('.browse [aria-current="page"]').boundingBox();
    assert.ok(Math.abs(after.y - before.y) < 1);
    assert.equal(after.height, before.height);
    assert.equal(await page.evaluate(() => window.scrollY), 0);
  });
  await page.setViewportSize({width: 1280, height: 720});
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
  await followGuide('serve', async () => {
    assert.ok(await page.isHidden('.browse nav'));
    assert.ok(await page.isVisible('#search'));
  });
  for (const slug of ['', 'environment/', 'compile-server/', 'sandboxes/']) {
    await page.goto(docs + slug);
    for (const width of [320, 390, 850, 851, 1101, 1440]) {
      await page.setViewportSize({width, height: 900});
      assert.equal(await page.evaluate(() => document.body.scrollWidth), width, slug);
    }
  }
  await page.goto(docs + 'tenants/');
  await page.waitForURL(docs + 'sandboxes/');
  await page.click('.foot-nav a[href="../../"]');
  await page.waitForURL('https://offscript.test/');
  await page.click('a[href="#playground"]');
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
  // A laptop's first screen shows the four results, each linked to its chart.
  assert.equal(await page.locator('#overview .fact').count(), 4);
  for (const link of await page.locator('#overview .fact').all()) {
    assert.equal(await page.locator(await link.getAttribute('href')).count(), 1);
  }
  for (const [width, height] of [[1280, 800], [1440, 900]]) {
    await page.setViewportSize({ width, height });
    const end = await page.locator('#overview .facts').evaluate(el => el.getBoundingClientRect().bottom + scrollY);
    assert.ok(end <= height, `results end at ${end}px on a ${width}×${height} screen`);
  }
  for (const width of [320, 390, 780, 820, 1041, 1440]) {
    await page.setViewportSize({ width, height: 900 });
    await checkHeaderActions();
    assert.equal(await page.evaluate(() => document.body.scrollWidth), width);
    const compatibility = await page.locator('#ecosystem').boundingBox();
    const quickstart = await page.locator('#use').boundingBox();
    assert.ok(compatibility.y < quickstart.y);
    // The last cell used to keep its desktop width in the stacked layout.
    if (width <= 390) {
      const cells = comparison.locator('tbody tr:first-child td');
      const first = await cells.first().boundingBox();
      const last = await cells.last().boundingBox();
      assert.equal(last.width, first.width);
    }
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
  let firstChecker;
  assert.equal(await page.locator('#pg-sample option').count(), samples.length);
  for (const [i, expected] of samples.entries()) {
    await page.selectOption('#pg-sample', String(i));
    assert.equal(await page.textContent('#pg-hl'), await editor.inputValue() + '\n');
    const rows = (await editor.inputValue()).split('\n').length;
    assert.equal(await page.textContent('#pg-lines'), Array.from({ length: rows }, (_, i) => i + 1).join('\n'));
    assert.ok(await page.locator('#pg-hl .t').count());
    await run(expected);
    assert.match(await page.textContent('#pg-status'), /^Tier 0/);
    assert.equal(await page.locator('#pg-times strong').count(), 3);
    assert.doesNotMatch(await page.textContent('#pg-times'), /Cached|download/i);
    if (i === 0) {
      const worker = page.workers().find(w => w.url().endsWith('/playground-worker.js'));
      firstChecker = await worker.evaluateHandle(() => warmCompiler.run);
      const measured = await page.evaluate(() => window.timing);
      const total = measured.checkMs + measured.initMs + measured.runMs;
      const shown = (await page.textContent('#pg-status')).split(' · ')[1];
      const seconds = shown.endsWith(' s');
      const value = parseFloat(shown.replace('<', '')) * (seconds ? 1000 : 1);
      assert.ok(Math.abs(value - total) <= (seconds ? 5.01 : 0.51));
      await run(expected);
      assert.match(await page.textContent('#pg-times'), /Cached/);
    }
    if (i === 1) {
      // A different source must exercise the same compiler, not cached bytecode.
      assert.equal(await firstChecker.evaluate(run => run === warmCompiler.run), true);
      await firstChecker.dispose();
    }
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
    ['interface Array<T> { index: string }', /RegExpMatchArray/, 'err'],
    ['console.log("ok".match(/ok/)?.index)', /^0/],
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

  // Language-specific tokens must preserve the original text for Copy and Run.
  for (const [guide, file, token] of [
    ['rust', 'Cargo.toml', 'dependencies'], ['rust', 'src/main.rs', 'fn'],
    ['hosts', 'Rust', 'impl'], ['install', 'Shell', 'curl'],
    ['serve', 'Second terminal', 'curl'], ['containers', 'Dockerfile', 'FROM'],
    ['files', 'tasks.json', '"'], ['modules', 'entry.mjs', 'import']
  ]) {
    await page.goto(docs + guide + '/');
    const spans = await page.locator(`pre[data-label="${file}"] code span`).allTextContents();
    assert.ok(spans.some(value => value.includes(token)), file);
  }
  const examples = {
    compile: [/Hello, Offscript!/, /guide\.md/],
    modules: [/\$19\.50/, /Hello, Ada!/],
    packages: [/hello-offscript-packages/],
    arguments: [/HELLO, ADA \(STAGING\)/],
    node: [/index\.ts c12b310eda33 6f6b/],
    files: [/3 tasks: parse, check, compile/],
    sqlite: [/1 Read docs\s+2 Run checks\s+total 3/],
    'web-apis': [/offscript updated 42 c12b310eda33/],
    encoding: [/bytes 22 42 9\s+roundtrip true Offscript bytes: café\s+base64 aGVsbG8= hello/],
    fetch: [/GET \/items → 200[\s\S]*"alpha","beta"/, /ok alpha, beta\s+http 404 not found/,
      /GET \/slow → 504[\s\S]*aborted TimeoutError/],
    workers: [/"worker":"[a-z0-9]+","hits":1/],
    serve: [/Hello from \/status/],
    routing: [/Hello, Ada/],
    'json-api': [/"quantity":2/],
    hono: [/"id":"42"/],
    ssr: [/&lt;script/],
    'http-streams': [/chunk 3/],
    'compile-server': [/"path":"\/health"/],
    tiering: [/19900/],
    'native-typescript': [/300/],
    playground: [/6 \* 7 = 42/],
    typescript: [/not assignable/, /36/],
    run: [/Hello, Offscript!/, /2, 4, 6/, /ESM true/]
  };
  for (const name of guides) {
    const source = fs.readFileSync(path.join(__dirname, '..', 'docs/guides', name + '.html'), 'utf8');
    assert.equal((source.match(/ data-run/g) || []).length, examples[name]?.length || 0, name);
  }
  // Exercise the native Edit submission with storage disabled and all
  // background requests for guide HTML blocked. Only the public edit marker
  // reaches the static host. The project belongs in the fragment.
  const editedURL = url => url.pathname === '/playground/' &&
    url.search === '?edit=1' && url.hash.startsWith('#project=');
  // Every project file opens in the editor. Only entry files have Run and output.
  const tab = await browser.newPage();
  await tab.route('**/*', route => {
    const request = route.request();
    const url = new URL(request.url());
    if (url.pathname.startsWith('/docs/') && url.pathname.endsWith('/') && !request.isNavigationRequest()) {
      errors.push('Unexpected guide lookup ' + url.pathname);
      return route.abort();
    }
    return serveAsset(route);
  });
  tab.on('pageerror', error => errors.push(error.message));
  await tab.addInitScript(() => {
    Object.defineProperty(window, 'sessionStorage', {get() { throw Error('Storage disabled'); }});
  });
  for (const [name, patterns] of Object.entries(examples)) {
    await page.goto(docs + name + '/');
    const blocks = page.locator('.body pre[data-run]');
    assert.equal(await blocks.count(), patterns.length);
    const sources = page.locator('.body pre[data-label]');
    for (const [i, source] of (await sources.all()).entries()) {
      const label = await source.getAttribute('data-label');
      if (!/\.(?:[cm]?[jt]s|json)$/.test(label)) continue;
      assert.equal(await source.locator('.copy').count(), 1, name + '/' + label);
      // This CLI example imports a binary built locally with Clang.
      if (name === 'modules' && label === 'sum.ts') {
        assert.equal(await source.locator('.example-actions').count(), 0);
        continue;
      }
      assert.equal(await source.locator('.example-edit').count(), 1, name + '/' + label);
      const isEntry = await source.getAttribute('data-run') !== null;
      assert.equal(await source.locator('.example-run').count(), Number(isEntry), name + '/' + label);
      assert.equal(await source.locator('.example-output').count(), Number(isEntry), name + '/' + label);
      if (isEntry) assert.equal(await source.locator('.example-run').getAttribute('aria-label'), 'Run ' + label);
      const code = await source.locator('code').textContent();
      await tab.goto(docs + name + '/');
      const block = tab.locator('.body pre[data-label]').nth(i);
      await block.locator('.example-edit').click();
      await tab.waitForURL(editedURL);
      await tab.waitForSelector('#pg-sample:enabled');
      assert.equal(await tab.inputValue('#pg-files'), label);
      assert.equal(await tab.inputValue('#pg-code'), code);
      assert.equal(await tab.textContent('#pg-hl'), code + '\n');
      assert.equal(await tab.textContent('#pg-status'), 'Ready');
      const expected = await source.evaluate(pre => {
        const {entry} = offscriptRunner.guideExamples(document).get(pre);
        return offscriptRunner.exampleInput(entry, pre.dataset.label);
      });
      assert.equal(await tab.inputValue('#pg-entry'), expected.entry);
      const fields = new URLSearchParams(new URL(tab.url()).hash.slice(1));
      assert.deepEqual(JSON.parse(fields.get('project')), expected);
      assert.equal(await tab.inputValue('#pg-mode'), expected.mode);
      assert.equal(await tab.inputValue('#pg-argv'), (expected.argv || []).join('\n'));
      assert.equal(await tab.inputValue('#pg-upstream'), expected.upstream || '');
      if (expected.request) {
        assert.equal(await tab.inputValue('#pg-method'), expected.request.method);
        assert.equal(await tab.inputValue('#pg-url'), expected.request.url);
        assert.equal(await tab.inputValue('#pg-body'), expected.request.body);
      }
    }
    if (['files', 'packages', 'fetch'].includes(name)) {
      await page.setViewportSize({width: 320, height: 760});
      assert.equal(await page.evaluate(() => document.body.scrollWidth), 320);
      await page.setViewportSize({width: 1200, height: 840});
    }
    if (!live && ['hono', 'ssr'].includes(name)) continue;
    for (const [index, pattern] of patterns.entries()) {
      const block = blocks.nth(index);
      await block.locator('.example-run').click();
      await block.locator('.example-run', {hasText: 'Run'}).waitFor();
      const output = await block.locator('.example-output').textContent();
      assert.match(output, pattern, name + ' → ' + output.slice(0, 500));
      const expectedError = name === 'typescript' && index === 0;
      assert.equal(await block.getAttribute('data-state'), expectedError ? 'err' : 'ok');
      assert.equal(await block.locator('.run-times strong').count(), expectedError ? 1 : 3);
    }
  }
  for (const suffix of ['', '#project=%7B', '#project=' + encodeURIComponent(JSON.stringify({
    entry:'x.js', mode:'node', current:'missing.js', files:{'x.js':'console.log(1)'}
  }))]) {
    await tab.goto('https://offscript.test/playground/?edit=1' + suffix);
    await tab.waitForSelector('#pg-sample:enabled');
    assert.equal(await tab.textContent('#pg-status'), 'Example unavailable');
    assert.equal(await tab.inputValue('#pg-code'), '');
    await tab.goto('https://offscript.test/');
  }
  await tab.close();
  const example = page.locator('pre[data-run]').first();
  const code = await example.locator('code').textContent();
  await example.locator('.example-edit').click();
  await page.waitForURL(editedURL);
  await page.waitForSelector('#pg-sample:enabled');
  assert.equal(await editor.inputValue(), code);
  await run(/Hello, Offscript!/);
  await editor.fill('const g = globalThis as any; g.n = (g.n ?? 0) + 1; console.log(g.n);');
  await run(/^1\s*$/);
  assert.doesNotMatch(await page.textContent('#pg-times'), /Cached/);
  await run(/^1\s*$/);
  assert.match(await page.textContent('#pg-times'), /Cached/);
  for (const width of [320, 390, 851, 1101, 1440]) {
    await page.setViewportSize({width, height: 850});
    assert.equal(await page.evaluate(() => document.body.scrollWidth), width);
    assert.deepEqual(await editor.boundingBox(), await page.locator('#pg-hl').boundingBox());
  }

  await page.goto('https://offscript.test/');
  await editor.fill('console.log("draft from home");');
  await page.click('#pg-expand');
  await page.waitForURL('https://offscript.test/playground/#edit');
  assert.equal(await editor.inputValue(), 'console.log("draft from home");');
  await run(/draft from home/);

  // Sharing a benchmark URL should land directly on its chart even if the
  // surrounding section is collapsed when visitors open the homepage.
  for (const id of ['http-standalone', 'http-hono']) {
    await page.goto('https://offscript.test/#' + id);
    await page.locator('#' + id + ' .rows').first().waitFor({state: 'visible'});
  }

  await page.goto(docs + 'files/');
  await page.locator('pre[data-label="tasks.json"] .example-edit').click();
  await page.waitForURL(editedURL);
  await page.reload();
  assert.equal(await page.inputValue('#pg-mode'), 'node');
  assert.equal(await page.inputValue('#pg-files'), 'tasks.json');
  assert.equal(await page.inputValue('#pg-entry'), 'files.ts');
  await run(/3 tasks:/);
  assert.match(await page.textContent('#pg-changes'), /out\/summary.txt/);
  await page.selectOption('#pg-files', 'tasks.json');
  await editor.fill('["changed"]');
  await run(/1 tasks: changed/);

  await page.goto(docs + 'fetch/');
  downloads.length = 0;
  await page.locator('pre[data-label="gateway.ts"] .example-edit').click();
  await page.waitForURL(editedURL);
  assert.equal(await page.inputValue('#pg-upstream'), 'upstream.ts');
  assert.equal(await page.inputValue('#pg-url'), 'http://127.0.0.1:8000/slow');
  await run(/.*/);
  assert.equal(await page.textContent('#pg-http-status'), 'HTTP 504');
  assert.ok(downloads.includes('offscript-project.wasm.gz'));
  assert.ok(!downloads.includes(runtime));
  await page.fill('#pg-url', '/items');
  await run(/.*/);
  assert.match(await page.textContent('#pg-times'), /Cached/);
  assert.equal(await page.textContent('#pg-http-status'), 'HTTP 200');
  assert.match(await page.textContent('#pg-http-body'), /"alpha","beta"/);
  await page.selectOption('#pg-files', 'upstream.ts');
  await editor.fill((await editor.inputValue()).replace('"alpha"', '"edited"'));
  await run(/.*/);
  assert.match(await page.textContent('#pg-http-body'), /"edited","beta"/);

  await page.goto(docs + 'web-apis/');
  await checkHeaderLinks();
  await page.locator('.example-edit').click();
  await page.waitForURL(editedURL);
  assert.equal(await page.inputValue('#pg-mode'), 'script');
  assert.equal(await page.inputValue('#pg-entry'), 'web.mjs');
  const web = await editor.inputValue();
  await editor.fill(web.replace('users/42', 'users/73').replace('encode("offscript")', 'encode("abc")'));
  await run(/offscript updated 73 ba7816bf8f01/);
  // Hash only the requested view, including inputs larger than the guest scratch buffer.
  await editor.fill(`const bytes = new Uint8Array(131075);
bytes[0] = 1;
const digest = await crypto.subtle.digest({name: "SHA-256"}, bytes.subarray(3));
console.log(new Uint8Array(digest).join(","));
const random = new Uint8Array(32);
console.log(crypto.getRandomValues(random) === random, crypto.randomUUID().length);`);
  const expected = require('node:crypto').createHash('sha256').update(Buffer.alloc(131072)).digest();
  await run(new RegExp(expected.join(',') + '\\s+true 36'));
  await editor.fill(web.replace('SHA-256', 'SHA-512'));
  await run(/NotSupportedError/, 'err');

  await page.goto('https://offscript.test/playground/');
  await checkHeaderLinks();
  await page.locator('.nav').getByRole('link', {name: 'Rust SDK', exact: true}).click();
  await page.waitForURL(docs + 'rust/');
  await page.goto('https://offscript.test/playground/');
  await testProjectEditor(page, live);
  await page.selectOption('#pg-sample', '0');
  const project = (mode, code, options = {}) => page.evaluate(input =>
    new Promise(resolve => offscriptRunner.run(input, (state, status, note, output, phases, result) => {
      if (state !== 'run') resolve({state, output, phases, result});
    })), {entry:'main.ts', files:{'main.ts':code}, mode, ...options});
  const handler = `let count = 0;
    export default {fetch(r: Request) { return new Response(++count + ":" + new URL(r.url).pathname); }};`;
  let check = await project('http', handler, {request:{url:'/first'}});
  assert.equal(check.result?.response.body, '1:/first', check.output);
  check = await project('http', handler, {request:{url:'/second'}});
  assert.equal(check.phases[0], 'Cached');
  assert.equal(check.result.response.body, '1:/second');
  const command = 'console.log(process.argv[2], process.env.DEMO)';
  check = await project('node', command, {argv:['first'],env:{DEMO:'one'}});
  assert.match(check.output, /first one/);
  check = await project('node', command, {argv:['second'],env:{DEMO:'two'}});
  assert.equal(check.phases[0], 'Cached');
  assert.match(check.output, /second two/);
  check = await project('script', '', {files:{
    'main.ts':'import { f } from "./lib.ts"; console.log(f("bad"))',
    'lib.ts':'export function f(x:number) { return x * 2 }'
  }});
  assert.equal(check.state, 'err');
  assert.match(check.output, /main\.ts:1:.*not assignable/);
  // Changes to globals can invalidate a declaration inside the built-in
  // library. Neither an error nor a successful check may affect the next run.
  check = await project('script', '', {files:{
    'main.ts':'import "./augmentation.ts";',
    'augmentation.ts':'export {}; declare global { interface Array<T> { index: string } }'
  }});
  assert.equal(check.state, 'err');
  assert.match(check.output, /RegExpMatchArray/);
  check = await project('script', '', {files:{
    'main.ts':'import type { Value } from "./local.d.ts"; const v: Value = 1;',
    'local.d.ts':'export type Value = MissingLocalType;'
  }});
  assert.equal(check.state, 'err');
  assert.match(check.output, /local\.d\.ts:1:.*MissingLocalType/);
  check = await project('script', 'const n: number | undefined = "a".match(/a/)?.index; console.log(n);');
  assert.equal(check.state, 'ok', check.output);
  assert.match(check.output, /^0/);
  check = await project('script', 'await Promise.reject(new Error("rejected"));');
  assert.equal(check.state, 'err');
  assert.match(check.output, /rejected/);
  // Timer order survives cancellation and slot reuse. No wall-clock delay.
  check = await project('node', `const id = setTimeout(() => console.log('cancelled'), 1);
    setTimeout(() => console.log('last'), 60000);
    setTimeout(() => console.log('first'), 10);
    clearTimeout(id);
    setTimeout(() => console.log('second'), 10);`);
  assert.equal(check.output, 'first\nsecond\nlast\n');
  const filesForFetch = {
    'main.ts': `const r = await fetch('http://127.0.0.1:8081/echo', {
      method:'POST', headers:{'x-name':'offscript'}, body:'body'
    });
    console.log(r.status, r.headers.get('x-reply'), await r.text());`,
    'upstream.ts': `export default {async fetch(r: Request) {
      return new Response(r.headers.get('x-name') + ':' + await r.text(), {status:201, headers:{'x-reply':'ok'}});
    }};`
  };
  const echo = () => project('node', '', {files:filesForFetch, upstream:'upstream.ts'});
  check = await echo();
  assert.match(check.output, /201 ok offscript:body/);
  check = await project('node', '', {files:filesForFetch});
  assert.match(check.output, /no fetch handler/);
  filesForFetch['main.ts'] = filesForFetch['main.ts'].replace('8081', '8082');
  check = await echo();
  assert.match(check.output, /only serves/);
  filesForFetch['upstream.ts'] = 'const bad: number = "invalid";' + filesForFetch['upstream.ts'];
  check = await echo();
  assert.match(check.output, /upstream\.ts:1:.*not assignable/);

  // Offsets and chunks that cross both the 32 KiB scratch and 64 KiB codec buffers.
  const codec = code => project('script', '', {entry:'stream.mjs', files:{'stream.mjs':code}});
  check = await codec(`const bytes = new Uint8Array(131080);
    bytes[4] = 10;
    bytes[65542] = 20;
    bytes[131075] = 30;
    for (const format of ['gzip', 'deflate', 'deflate-raw']) {
      const stream = new Response(bytes.subarray(4, 131076)).body
        .pipeThrough(new CompressionStream(format))
        .pipeThrough(new DecompressionStream(format));
      const result = new Uint8Array(await new Response(stream).arrayBuffer());
      console.log(format, result.length, result[0], result[65538], result[131071]);
    }`);
  assert.equal(check.output, ['gzip', 'deflate', 'deflate-raw'].map(f => f + ' 131072 10 20 30\n').join(''));
  check = await codec(`const stream = new Response('broken').body.pipeThrough(new DecompressionStream('gzip'));
    await new Response(stream).arrayBuffer();`);
  assert.match(check.output, /Invalid compression/);
  check = await codec(`const stream = new Response(new Uint8Array(4 * 1024 * 1024)).body
    .pipeThrough(new CompressionStream('gzip')).pipeThrough(new DecompressionStream('gzip'));
    await new Response(stream).arrayBuffer();`);
  assert.match(check.output, /exceeded 4 MiB/);
  check = await project('node', 'import "node:net";');
  assert.match(check.output, /CLI/);
  check = await project('script', 'console.log("x".repeat(70000));');
  assert.match(check.output, /64 KiB/);
  if (live) {
    // No explicit versions. The resolver should find and pin both packages.
    check = await project('script', 'import odd from "is-odd"; console.log(odd(5));');
    assert.match(check.output, /true/);
    assert.ok(check.result.lock['is-odd'] && check.result.lock['is-number']);
    check = await project('script', 'import { z } from "zod"; console.log(z.object({name:z.string()}).parse({name:"Alice"}));');
    assert.match(check.output, /Alice/);
  }

  // Freeze the worker on a pending download, then advance the UI deadline.
  await page.goto('https://offscript.test/');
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
