'use strict';

function assert(cond, msg) {
  if (!cond) throw new Error('FAIL: ' + msg);
}

function assertEq(actual, expected, msg) {
  if (actual !== expected) {
    throw new Error('FAIL: ' + msg + ' (expected ' + JSON.stringify(expected) + ', got ' + JSON.stringify(actual) + ')');
  }
}

async function testLazyTextFetch() {
  const dec = new TextDecoder();

  // 1. Response.json default reader + bodyUsed + disturbed check
  {
    const res = Response.json({ name: 'Robin' });
    assertEq(res.bodyUsed, false, 'json bodyUsed before read');
    const reader = res.body.getReader();
    const r1 = await reader.read();
    assertEq(r1.done, false, 'json r1 done');
    assert(r1.value instanceof Uint8Array, 'json r1 Uint8Array');
    assertEq(dec.decode(r1.value), '{"name":"Robin"}', 'json r1 text');
    assertEq(res.bodyUsed, true, 'json bodyUsed after read');
    const r2 = await reader.read();
    assertEq(r2.done, true, 'json r2 done');
    assertEq(r2.value, undefined, 'json r2 value');
    let threw = false;
    try { await res.text(); } catch (e) { threw = e instanceof TypeError; }
    assert(threw, 'json res.text() after read rejects');
  }

  // 2. Empty string Response: default reader, BYOB reader, pipeTo
  {
    const rDef = new Response('');
    const rd = rDef.body.getReader();
    const first = await rd.read();
    assertEq(first.done, true, 'empty default done');
    assertEq(first.value, undefined, 'empty default value');

    const rByob = new Response('');
    const rb = rByob.body.getReader({ mode: 'byob' });
    const bFirst = await rb.read(new Uint8Array(8));
    assertEq(bFirst.done, true, 'empty byob done');
    assertEq(bFirst.value.byteLength, 0, 'empty byob length');

    const rPipe = new Response('');
    let writes = 0, closed = 0;
    const ws = new WritableStream({
      write() { writes++; },
      close() { closed++; },
    });
    await rPipe.body.pipeTo(ws);
    assertEq(writes, 0, 'empty pipeTo writes');
    assertEq(closed, 1, 'empty pipeTo closed');
    assertEq(rPipe.bodyUsed, true, 'empty pipeTo bodyUsed');

    const rPipeNoClose = new Response('');
    let ncClosed = 0;
    const ws2 = new WritableStream({ close() { ncClosed++; } });
    await rPipeNoClose.body.pipeTo(ws2, { preventClose: true });
    assertEq(ncClosed, 0, 'empty pipeTo preventClose');
    assertEq(ws2.locked, false, 'empty pipeTo preventClose unlocked');
    await ws2.close();
    assertEq(ncClosed, 1, 'empty pipeTo manual close');
  }

  // 3. BYOB reader partial reads, exact read, larger buffer, min option, incomplete element
  {
    const text = 'héllo 🚀 世界!';
    const expected = new TextEncoder().encode(text);

    // Partial reads (4 bytes at a time)
    const res1 = new Response(text);
    const reader1 = res1.body.getReader({ mode: 'byob' });
    const out1 = [];
    while (true) {
      const { value, done } = await reader1.read(new Uint8Array(4));
      if (value && value.byteLength > 0) out1.push(...value);
      if (done) break;
    }
    assertEq(out1.length, expected.length, 'byob partial total len');
    assertEq(dec.decode(new Uint8Array(out1)), text, 'byob partial text');

    // Buffer larger than payload
    const res2 = new Response('hello');
    const reader2 = res2.body.getReader({ mode: 'byob' });
    const b1 = await reader2.read(new Uint8Array(32));
    assertEq(b1.done, false, 'byob large first done');
    assertEq(dec.decode(b1.value), 'hello', 'byob large first text');
    const b2 = await reader2.read(new Uint8Array(8));
    assertEq(b2.done, true, 'byob large second done');
    assertEq(b2.value.byteLength, 0, 'byob large second len');

    // BYOB with min > available bytes settles with done:true and partial bytes
    const res3 = new Response('abcd');
    const reader3 = res3.body.getReader({ mode: 'byob' });
    const b3 = await reader3.read(new Uint8Array(8), { min: 6 });
    assertEq(b3.done, true, 'byob min>len done');
    assertEq(dec.decode(b3.value), 'abcd', 'byob min>len text');

    // BYOB with Uint16Array aligned payload
    const res4 = new Response('abcd');
    const reader4 = res4.body.getReader({ mode: 'byob' });
    const b4 = await reader4.read(new Uint16Array(4));
    assertEq(b4.done, false, 'byob u16 done');
    assertEq(b4.value.length, 2, 'byob u16 element length');
    assertEq(b4.value.byteLength, 4, 'byob u16 byteLength');
  }

  // 4. Multi-KB UTF-8 Response + pipeTo (sync write, async write, preventClose, abort, error)
  {
    const bigText = ('héllo 🚀 ' + 'x'.repeat(200)).repeat(600);
    const bigBytes = new TextEncoder().encode(bigText);

    // Sync write + synchronous lock state check
    const resSync = new Response(bigText);
    const chunks = [];
    let closed = false;
    const wsSync = new WritableStream({
      write(chunk) { chunks.push(chunk); },
      close() { closed = true; },
    });
    const pipePromise = resSync.body.pipeTo(wsSync);
    assertEq(resSync.body.locked, true, 'pipeTo locks source synchronously');
    assertEq(wsSync.locked, true, 'pipeTo locks dest synchronously');
    assertEq(resSync.bodyUsed, true, 'pipeTo sets bodyUsed synchronously');
    await pipePromise;
    assertEq(closed, true, 'pipeTo closed dest');
    assertEq(resSync.body.locked, false, 'pipeTo releases source');
    assertEq(wsSync.locked, false, 'pipeTo releases dest');
    let total = 0;
    for (const c of chunks) total += c.byteLength;
    assertEq(total, bigBytes.byteLength, 'pipeTo big UTF-8 byte count');
    assertEq(dec.decode(chunks[0]), bigText, 'pipeTo big UTF-8 content');

    let textAfterPipeFailed = false;
    try { await resSync.text(); } catch (e) { textAfterPipeFailed = e instanceof TypeError; }
    assert(textAfterPipeFailed, 'res.text() after pipeTo rejects');

    // Async write returning pending Promise
    const resAsync = Response.json({ ok: true, n: 42 });
    let gotAsync = '';
    let asyncClosed = false;
    const wsAsync = new WritableStream({
      write(chunk) {
        return new Promise((resolve) => {
          Promise.resolve().then(() => {
            gotAsync += dec.decode(chunk);
            resolve();
          });
        });
      },
      close() { asyncClosed = true; },
    });
    await resAsync.body.pipeTo(wsAsync);
    assertEq(gotAsync, '{"ok":true,"n":42}', 'pipeTo async write content');
    assertEq(asyncClosed, true, 'pipeTo async write closed');

    // Async start on WritableStream
    const resAsyncStart = new Response('delayed-start');
    let gotStart = '';
    const wsStart = new WritableStream({
      start() { return Promise.resolve().then(() => {}); },
      write(chunk) { gotStart += dec.decode(chunk); },
    });
    await resAsyncStart.body.pipeTo(wsStart);
    assertEq(gotStart, 'delayed-start', 'pipeTo async start content');

    // preventClose: true
    const resPC = new Response('keep-open');
    let pcGot = '', pcClosed = false;
    const wsPC = new WritableStream({
      write(chunk) { pcGot += dec.decode(chunk); },
      close() { pcClosed = true; },
    });
    await resPC.body.pipeTo(wsPC, { preventClose: true });
    assertEq(pcGot, 'keep-open', 'pipeTo preventClose content');
    assertEq(pcClosed, false, 'pipeTo preventClose did not close');
    assertEq(wsPC.locked, false, 'pipeTo preventClose unlocked');

    // WritableStream with no write callback
    const resNoWrite = new Response('ignored');
    let nwClosed = false;
    await resNoWrite.body.pipeTo(new WritableStream({ close() { nwClosed = true; } }));
    assertEq(nwClosed, true, 'pipeTo sink without write closes');

    // Pre-aborted AbortSignal
    const ac1 = new AbortController();
    ac1.abort('stop-now');
    const resAb1 = new Response('never-written');
    let ab1Writes = 0, ab1AbortReason = null;
    const wsAb1 = new WritableStream({
      write() { ab1Writes++; },
      abort(r) { ab1AbortReason = r; },
    });
    let ab1Err = null;
    try { await resAb1.body.pipeTo(wsAb1, { signal: ac1.signal }); } catch (e) { ab1Err = e; }
    assertEq(ab1Err, 'stop-now', 'pre-aborted signal rejects with reason');
    assertEq(ab1Writes, 0, 'pre-aborted signal skips write');
    assertEq(ab1AbortReason, 'stop-now', 'pre-aborted signal aborts dest');

    // Synchronous abort right after pipeTo call (before microtask)
    const ac2 = new AbortController();
    const resAb2 = new Response('aborted-before-microtask');
    let ab2Writes = 0;
    const wsAb2 = new WritableStream({ write() { ab2Writes++; } });
    const pAb2 = resAb2.body.pipeTo(wsAb2, { signal: ac2.signal });
    ac2.abort('sync-abort');
    let ab2Err = null;
    try { await pAb2; } catch (e) { ab2Err = e; }
    assertEq(ab2Err, 'sync-abort', 'sync abort rejects with reason');
    assertEq(ab2Writes, 0, 'sync abort skips write');

    // Erroring WritableStream (throwing write: rejects when closing, fulfills with preventClose)
    for (const preventClose of [false, true]) {
      const resErr = new Response('boom');
      const wsErr = new WritableStream({
        write() { throw new Error('write-fail-' + preventClose); },
      });
      let caught = null;
      try { await resErr.body.pipeTo(wsErr, { preventClose }); } catch (e) { caught = e; }
      if (preventClose) {
        assertEq(caught, null, 'pipeTo throwing write fulfills with preventClose=true');
      } else {
        assert(caught && caught.message === 'write-fail-false', 'pipeTo throwing write rejects with preventClose=false');
      }
    }

    // WritableStream controller.error() inside write
    for (const preventClose of [false, true]) {
      const resErr2 = new Response('boom2');
      const wsErr2 = new WritableStream({
        write(_chunk, ctrl) { ctrl.error(new Error('ctrl-err-' + preventClose)); },
      });
      let caught2 = null;
      try { await resErr2.body.pipeTo(wsErr2, { preventClose }); } catch (e) { caught2 = e; }
      if (preventClose) {
        assertEq(caught2, null, 'pipeTo controller.error fulfills with preventClose=true');
      } else {
        assert(caught2 && caught2.message === 'ctrl-err-false', 'pipeTo controller.error rejects with preventClose=false');
      }
    }

    // Response.clone() after .body access (tee)
    const resClone = new Response('clone-me');
    void resClone.body;
    const cloned = resClone.clone();
    const [t1, t2] = await Promise.all([resClone.text(), cloned.text()]);
    assertEq(t1, 'clone-me', 'clone original text');
    assertEq(t2, 'clone-me', 'clone copy text');
  }
}

async function testNodeCompat() {
  if (typeof process !== 'object' || typeof process.getBuiltinModule !== 'function') return;

  const { EventEmitter, errorMonitor } = process.getBuiltinModule('node:events');
  const path = process.getBuiltinModule('node:path');
  const { AsyncLocalStorage } = process.getBuiltinModule('node:async_hooks');

  // -------------------------------------------------------------------------
  // 1. setImmediate check-phase ordering, clearImmediate, recursion, errors
  // -------------------------------------------------------------------------
  {
    const log = [];
    await new Promise((resolve) => {
      setImmediate(() => {
        log.push('i1');
        Promise.resolve().then(() => log.push('m1'));
        process.nextTick(() => {
          log.push('t1');
          process.nextTick(() => log.push('t1.2'));
        });
      });
      setImmediate(function (a, b, c, d) {
        log.push('i2:' + (this._destroyed === true) + ':' + [a, b, c, d].join(','));
        Promise.resolve().then(() => log.push('m2'));
      }, 1, undefined, 'x', 4);
      setImmediate(() => {
        log.push('i3');
        resolve();
      });
    });
    assertEq(log.join(' '), 'i1 t1 t1.2 m1 i2:true:1,,x,4 m2 i3', 'setImmediate tick/microtask order');

    // clearImmediate inside immediate #1 and inside its microtask
    const log2 = [];
    await new Promise((resolve) => {
      setImmediate(() => {
        log2.push('a');
        clearImmediate(second);
        Promise.resolve().then(() => clearImmediate(third));
      });
      const second = setImmediate(() => log2.push('never-2'));
      const third = setImmediate(() => log2.push('never-3'));
      setImmediate((x) => {
        log2.push('d:' + x);
        resolve();
      }, 99);
    });
    assertEq(log2.join(' '), 'a d:99', 'clearImmediate cancels queued batch items');

    // AsyncLocalStorage frame preservation across immediates
    const als = new AsyncLocalStorage();
    const alsLog = [];
    await new Promise((resolve) => {
      als.run('f1', () => setImmediate(() => {
        alsLog.push('i1:' + als.getStore());
        process.nextTick(() => alsLog.push('t1:' + als.getStore()));
        Promise.resolve().then(() => alsLog.push('m1:' + als.getStore()));
      }));
      als.run('f2', () => setImmediate(() => {
        alsLog.push('i2:' + als.getStore());
        resolve();
      }));
    });
    assertEq(alsLog.join(' '), 'i1:f1 t1:f1 m1:f1 i2:f2', 'setImmediate ALS context');

    // Recursive setImmediate (sync & microtask) must yield to setTimeout
    for (const viaMicrotask of [false, true]) {
      let timerFired = false;
      let spins = 0;
      await new Promise((resolve) => {
        setTimeout(() => { timerFired = true; }, 5);
        function spin() {
          spins++;
          if (timerFired || spins > 50000) { resolve(); return; }
          if (viaMicrotask) Promise.resolve().then(() => setImmediate(spin));
          else setImmediate(spin);
        }
        setImmediate(spin);
      });
      assertEq(timerFired, true, 'recursive setImmediate yields to setTimeout (viaMicrotask=' + viaMicrotask + ', spins=' + spins + ')');
    }

    // Throwing immediate does not drop remaining batch items
    const errLog = [];
    await new Promise((resolve) => {
      const onErr = (err) => errLog.push('caught:' + err.message);
      if (typeof addEventListener === 'function') {
        addEventListener('error', (ev) => { ev.preventDefault(); onErr(ev.error); }, { once: true });
      } else {
        process.once('uncaughtException', onErr);
      }
      setImmediate(() => { errLog.push('e1'); throw new Error('imm-boom'); });
      setImmediate(() => { errLog.push('e2'); });
      setImmediate(() => { errLog.push('e3'); resolve(); });
    });
    assertEq(errLog.sort().join(' '), 'caught:imm-boom e1 e2 e3', 'throwing immediate keeps batch going');
  }

  // -------------------------------------------------------------------------
  // 2. EventEmitter.emit (0..5 args, 1..4 listeners, primordial call, capture)
  // -------------------------------------------------------------------------
  {
    const ee = new EventEmitter();
    const seen = [];

    // Override .call on listener to prove emit uses primordial call, not handler.call
    function l1(...args) { seen.push('l1:' + (this === ee) + ':' + args.join(',')); }
    l1.call = () => { throw new Error('overridden .call should not be invoked'); };
    ee.on('ev', l1);
    ee.emit('ev');
    ee.emit('ev', 1);
    ee.emit('ev', 1, 2);
    ee.emit('ev', 1, 2, 3);
    ee.emit('ev', 1, 2, 3, 4);
    ee.emit('ev', 1, 2, 3, 4, 5);
    assertEq(seen.join('|'),
      'l1:true:|l1:true:1|l1:true:1,2|l1:true:1,2,3|l1:true:1,2,3,4|l1:true:1,2,3,4,5',
      'EventEmitter 1 listener 0..5 args');

    // 2, 3, 4 listeners + mid-emit mutation snapshot
    for (const count of [2, 3, 4]) {
      const e2 = new EventEmitter();
      const order = [];
      const fns = [];
      for (let i = 0; i < count; i++) {
        const fn = function (a, b) {
          order.push(i + ':' + (this === e2) + ':' + a + ':' + b);
          if (i === 0) {
            e2.removeListener('x', fns[count - 1]);
            e2.on('x', () => order.push('late'));
          }
        };
        fn.call = () => { throw new Error('overridden .call on multi listener'); };
        fns.push(fn);
        e2.on('x', fn);
      }
      e2.emit('x', 'A', 'B');
      assertEq(order.length, count, 'EventEmitter snapshot len=' + count);
      assertEq(order[count - 1], (count - 1) + ':true:A:B', 'EventEmitter snapshot last=' + count);
      // Next emit reflects mutations
      order.length = 0;
      e2.emit('x', 'C');
      assert(order.includes('late'), 'EventEmitter next emit includes added listener (len=' + count + ')');
    }

    // once with 0..4 args
    const eOnce = new EventEmitter();
    const onceLog = [];
    eOnce.once('a', function () { onceLog.push('a:' + (this === eOnce) + ':' + arguments.length); });
    eOnce.once('b', function (x, y) { onceLog.push('b:' + x + ',' + y); });
    eOnce.emit('a');
    eOnce.emit('a');
    eOnce.emit('b', 7, 8);
    eOnce.emit('b', 9, 10);
    assertEq(onceLog.join('|'), 'a:true:0|b:7,8', 'EventEmitter once');

    // captureRejections: true for 1, 2, 3 listeners
    for (const count of [1, 2, 3]) {
      const eCap = new EventEmitter({ captureRejections: true });
      const errs = [];
      eCap.on('error', (e) => errs.push(e.message));
      for (let i = 0; i < count; i++) {
        eCap.on('run', async () => {
          if (i === count - 1) throw new Error('rej-' + count);
        });
      }
      eCap.emit('run', 1);
      await new Promise((r) => setImmediate(r));
      assertEq(errs.join(','), 'rej-' + count, 'captureRejections len=' + count);
    }

    // errorMonitor + error listener + unhandled error throw
    const eErr = new EventEmitter();
    const mon = [];
    eErr.on(errorMonitor, (e) => mon.push('mon:' + e.message));
    eErr.on('error', (e) => mon.push('err:' + e.message));
    eErr.emit('error', new Error('boom'));
    assertEq(mon.join('|'), 'mon:boom|err:boom', 'errorMonitor + error');

    const eUnhandled = new EventEmitter();
    let threwUnhandled = false;
    try { eUnhandled.emit('error', new Error('unhandled')); } catch (e) { threwUnhandled = e.message === 'unhandled'; }
    assert(threwUnhandled, 'unhandled error event throws');
  }

  // -------------------------------------------------------------------------
  // 3. path.posix.join / path.join / path.posix.normalize edge cases
  // -------------------------------------------------------------------------
  {
    const pj = path.posix.join;
    assertEq(pj.length, 0, 'path.posix.join.length === 0');
    assertEq(pj(), '.', 'join()');
    assertEq(pj(''), '.', 'join("")');
    assertEq(pj('', ''), '.', 'join("", "")');
    assertEq(pj('', '', ''), '.', 'join("", "", "")');
    assertEq(pj('', '', '', ''), '.', 'join 4 empty');
    assertEq(pj('.'), '.', 'join(".")');
    assertEq(pj('..'), '..', 'join("..")');
    assertEq(pj('/'), '/', 'join("/")');
    assertEq(pj('/', '/'), '/', 'join("/", "/")');
    assertEq(pj('/', '//'), '/', 'join("/", "//")');
    assertEq(pj('/', '/api/greet'), '/api/greet', 'join("/", "/api/greet")');
    assertEq(pj('/', 'api/greet'), '/api/greet', 'join("/", "api/greet")');
    assertEq(pj('/app', 'api/greet'), '/app/api/greet', 'join("/app", "api/greet")');
    assertEq(pj('/app/', 'api/greet'), '/app/api/greet', 'join("/app/", "api/greet")');
    assertEq(pj('/app', '/api/greet'), '/app/api/greet', 'join("/app", "/api/greet")');
    assertEq(pj('/app/', '/api/greet'), '/app/api/greet', 'join("/app/", "/api/greet")');
    assertEq(pj('//', '/a'), '/a', 'join("//", "/a")');
    assertEq(pj('/a//b', 'c'), '/a/b/c', 'join("/a//b", "c")');
    assertEq(pj('a/b', './c'), 'a/b/c', 'join("a/b", "./c")');
    assertEq(pj('.', '/b'), 'b', 'join(".", "/b")');
    assertEq(pj('..', '/b'), '../b', 'join("..", "/b")');
    assertEq(pj('a/.', 'b'), 'a/b', 'join("a/.", "b")');
    assertEq(pj('a/..', 'b'), 'b', 'join("a/..", "b")');
    assertEq(pj('/a', 'b', '..'), '/a', 'join("/a", "b", "..")');
    assertEq(pj('/a', '.cache', 'file.js'), '/a/.cache/file.js', 'join .cache');
    assertEq(pj('/a/', '', 'b/'), '/a/b/', 'join trailing slash');
    assertEq(pj('a', 'b', 'c', 'd'), 'a/b/c/d', 'join 4 args');
    assertEq(pj('/a', '', 'b', '/c/', 'd/..', 'e'), '/a/b/c/e', 'join 6 args');

    // Type validation on every arg position
    for (const bad of [[123], ['a', null], ['a', 'b', 42], ['a', 'b', 'c', {}]]) {
      let ok = false;
      try { pj(...bad); } catch (e) { ok = e instanceof TypeError && e.code === 'ERR_INVALID_ARG_TYPE'; }
      assert(ok, 'join rejects non-string ' + JSON.stringify(bad));
    }
  }
}

(async () => {
  await testLazyTextFetch();
  await testNodeCompat();
  console.log('ok');
})();
