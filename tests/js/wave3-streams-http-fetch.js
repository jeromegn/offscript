'use strict';

function assert(cond, msg) {
  if (!cond) throw new Error('FAIL: ' + msg);
}

async function testWebStreams() {
  // 1. Flat queue compaction & mixed sizes (>300 chunks)
  {
    let ctrl;
    const rs = new ReadableStream(
      { start(c) { ctrl = c; } },
      { highWaterMark: 1000, size(x) { return typeof x === 'string' ? x.length : 1; } },
    );
    const reader = rs.getReader();
    for (let i = 0; i < 320; i++) {
      ctrl.enqueue(i % 7 === 0 ? 'abcd' : i);
      if (i >= 100 && i % 2 === 0) {
        const r = await reader.read();
        assert(!r.done, 'unexpected done during interleaved drain');
      }
    }
    ctrl.close();
    let remaining = 0;
    while (true) {
      const r = await reader.read();
      if (r.done) break;
      remaining++;
    }
    assert(remaining === 210, 'expected 210 remaining chunks, got ' + remaining);
  }

  // 2. Pull caching & pull error propagation
  {
    let pulls = 0;
    const rs = new ReadableStream({
      pull(c) {
        pulls++;
        if (pulls <= 5) c.enqueue(pulls);
        else c.close();
      },
    });
    const out = [];
    const ws = new WritableStream({ write(x) { out.push(x); } });
    await rs.pipeTo(ws);
    assert(out.join(',') === '1,2,3,4,5', 'pull pipe output: ' + out.join(','));
    assert(!rs.locked && !ws.locked, 'unlocked after pull pipe');

    const boom = new Error('pull-boom');
    const badPull = new ReadableStream({
      pull() { throw boom; },
    });
    let caught = null;
    try { await badPull.pipeTo(new WritableStream()); } catch (e) { caught = e; }
    assert(caught === boom, 'pull error propagated');
  }

  // 3. pipeTo batch drain + mid-batch async pause + re-entrant enqueue
  {
    let sc;
    let reentered = false;
    const rs = new ReadableStream({
      start(c) {
        sc = c;
        for (let i = 0; i < 20; i++) c.enqueue(i);
      },
    });
    const received = [];
    let closed = false;
    const ws = new WritableStream({
      write(chunk) {
        received.push(chunk);
        if (chunk === 5 && !reentered) {
          reentered = true;
          sc.enqueue(100);
          sc.close();
        }
        if (chunk === 10) {
          return new Promise((resolve) => Promise.resolve().then(resolve));
        }
      },
      close() { closed = true; },
    });
    const p = rs.pipeTo(ws);
    assert(rs.locked && ws.locked, 'locked during pipeTo');
    await p;
    assert(!rs.locked && !ws.locked, 'unlocked after pipeTo');
    assert(closed, 'sink closed');
    assert(received.length === 21 && received[20] === 100, 'reentrant batch drain: ' + received.length);
  }

  // 4. pipeTo with sink erroring mid-write (d.status === 'erroring') & highWaterMark: 0
  {
    const err = new Error('controller-error');
    let finishWrite;
    let wCtrl;
    const rs = new ReadableStream({
      start(c) { c.enqueue('a'); c.enqueue('b'); c.enqueue('c'); c.close(); },
    });
    const written = [];
    const ws = new WritableStream({
      start(c) { wCtrl = c; },
      write(chunk) {
        written.push(chunk);
        if (chunk === 'a') {
          return new Promise((resolve) => { finishWrite = resolve; });
        }
      },
    });
    const pipeP = rs.pipeTo(ws);
    await Promise.resolve();
    await Promise.resolve();
    wCtrl.error(err);
    finishWrite();
    let caught = null;
    try { await pipeP; } catch (e) { caught = e; }
    assert(caught === err, 'controller.error during in-flight write');
    assert(written.length === 1 && written[0] === 'a', 'stopped reading while erroring');
    assert(!rs.locked && !ws.locked, 'unlocked after erroring');

    // highWaterMark: 0 sink (backpressure starts true, source close still finishes)
    let closedZero = false;
    const zeroWs = new WritableStream({ close() { closedZero = true; } }, { highWaterMark: 0 });
    const emptyRs = new ReadableStream({ start(c) { c.close(); } });
    await emptyRs.pipeTo(zeroWs);
    assert(closedZero && !emptyRs.locked && !zeroWs.locked, 'hwm=0 close');
  }

  // 5. TransformStream with direct state refs
  {
    const ts = new TransformStream({
      transform(chunk, ctrl) { ctrl.enqueue(chunk * 2); },
      flush(ctrl) { ctrl.enqueue(99); },
    });
    const out = [];
    await ReadableStream.from([1, 2, 3])
      .pipeThrough(ts)
      .pipeTo(new WritableStream({ write(x) { out.push(x); } }));
    assert(out.join(',') === '2,4,6,99', 'transform output: ' + out.join(','));
  }

  // 6. Array.prototype numeric setter immunity
  {
    Object.defineProperty(Array.prototype, 0, {
      configurable: true,
      get() { throw new Error('Array.prototype[0] getter'); },
      set() { throw new Error('Array.prototype[0] setter'); },
    });
    try {
      const rs = new ReadableStream({
        start(c) { c.enqueue('safe-1'); c.enqueue('safe-2'); c.close(); },
      });
      const out = Object.create(null); let n = 0;
      await rs.pipeTo(new WritableStream({ write(x) { out[n++] = x; } }));
      assert(n === 2 && out[0] === 'safe-1' && out[1] === 'safe-2', 'prototype-safe queue');
    } finally {
      delete Array.prototype[0];
    }
  }
}

async function testWebFetch() {
  // Request without init & with plain init
  const r0 = new Request('https://example.com/api?name=Robin');
  assert(r0.method === 'GET' && r0.url === 'https://example.com/api?name=Robin', 'basic Request');
  const r1 = new Request('https://example.com/api', {
    method: 'POST',
    headers: new Headers({ 'content-type': 'application/json', 'x-req': '1' }),
    body: '{"ok":true}',
    mode: 'cors',
    credentials: 'include',
    cache: 'no-store',
    redirect: 'manual',
    referrer: 'about:client',
    referrerPolicy: 'no-referrer',
  });
  assert(r1.method === 'POST' && r1.headers.get('x-req') === '1', 'Request with init');
  assert(r1.credentials === 'include' && r1.cache === 'no-store' && r1.redirect === 'manual', 'Request enum fields');
  const r1c = r1.clone();
  assert(await r1.text() === '{"ok":true}' && await r1c.text() === '{"ok":true}', 'Request clone');

  const rLower = new Request('https://example.com/', { method: 'post', body: 'x' });
  assert(rLower.method === 'POST', 'lowercase method normalized');

  let threwForbidden = false;
  try { new Request('https://example.com/', { method: 'CONNECT' }); } catch (e) { threwForbidden = e instanceof TypeError; }
  assert(threwForbidden, 'forbidden method rejected');

  // Response with ReadableStream body and headers
  const enc = new TextEncoder();
  const rs = new ReadableStream({
    start(c) { c.enqueue(enc.encode('hello ')); c.enqueue(enc.encode('world')); c.close(); },
  });
  const res1 = new Response(rs, { status: 200, headers: { 'content-type': 'text/plain; charset=utf-8' } });
  assert(res1.status === 200 && res1.headers.get('content-type') === 'text/plain; charset=utf-8', 'Response stream headers');
  assert(await res1.text() === 'hello world', 'Response stream text');

  // Response with iterable headers getter invoked exactly once
  let iterGets = 0;
  const iterHeaders = {
    get [Symbol.iterator]() {
      iterGets++;
      return function* () { yield ['x-iter', 'yes']; };
    },
  };
  const res2 = new Response('ok', { status: 201, statusText: 'Created', headers: iterHeaders });
  assert(iterGets === 1, 'Symbol.iterator getter invoked once, got ' + iterGets);
  assert(res2.status === 201 && res2.statusText === 'Created' && res2.headers.get('x-iter') === 'yes', 'Response iterable headers');
  assert(await res2.text() === 'ok', 'Response lazy text');
}

async function testNodeUrlAndHttp() {
  const builtin = typeof process === 'object' && process.getBuiltinModule;
  if (!builtin) return;
  const urlMod = process.getBuiltinModule('node:url');
  const http = process.getBuiltinModule('node:http');

  // node:url fast path vs general path
  const p1 = urlMod.parse('/api/greet?name=Robin&a=1&a=2&empty=&flag', true);
  assert(p1.pathname === '/api/greet' && p1.search === '?name=Robin&a=1&a=2&empty=&flag', 'url.parse simple path');
  assert(p1.query.name === 'Robin' && Array.isArray(p1.query.a) && p1.query.a.join(',') === '1,2' &&
    p1.query.empty === '' && p1.query.flag === '', 'url.parse fast query');
  const p2 = urlMod.parse('/api/greet?name=Hello+World%21', true);
  assert(p2.query.name === 'Hello World!', 'url.parse encoded query fallback');
  const p3 = urlMod.parse('///triple?x=1', true);
  assert(p3.pathname === '///triple' && p3.query.x === '1', 'url.parse triple slash');
  const p4 = urlMod.parse('/plain', true);
  assert(p4.pathname === '/plain' && p4.search === null && Object.keys(p4.query).length === 0, 'url.parse no query');

  // node:http Wasm streaming header commit (flushHeaders + direct write + guards)
  const enc = new TextEncoder();
  const seen = [];
  const server = http.createServer((req, res) => {
    const route = req.url;
    if (route === '/flush-pipe') {
      res.setHeader('Content-Type', 'text/html; charset=utf-8');
      const rs = new ReadableStream({
        start(c) {
          for (let i = 0; i < 26; i++) c.enqueue(enc.encode('chunk-' + i + ';'));
          c.close();
        },
      });
      let started = false;
      const ws = new WritableStream({
        write(chunk) {
          if (!started) {
            started = true;
            res.flushHeaders();
            seen.push('flush:' + res.headersSent + ':' + res.statusMessage + ':' + res.hasHeader('date'));
          }
          res.write(chunk);
        },
        close() { res.end(); },
      });
      rs.pipeTo(ws);
    } else if (route === '/direct-write') {
      res.setHeader('x-mode', 'direct');
      res.write(enc.encode('part1-'));
      seen.push('direct:' + res.headersSent + ':' + res.statusMessage);
      res.write(enc.encode('part2'));
      res.end();
    } else if (route === '/no-headers') {
      res.flushHeaders();
      seen.push('nohdr:' + res.headersSent + ':' + res.hasHeader('date'));
      res.write(enc.encode('bare'));
      res.end();
    } else if (route === '/no-date') {
      res.sendDate = false;
      res.setHeader('x-nodate', '1');
      res.flushHeaders();
      seen.push('nodate:' + res.hasHeader('date') + ':' + res._header.includes('Date:'));
      res.write(enc.encode('nd'));
      res.end();
    } else if (route === '/custom-status') {
      res.statusCode = 201;
      res.statusMessage = 'Created';
      res.setHeader('x-st', '201');
      res.flushHeaders();
      res.write(enc.encode('created'));
      res.end();
    } else if (route === '/multi-cookie') {
      res.setHeader('X-Multi', ['a=1', 'b=2']);
      res.flushHeaders();
      res.write(enc.encode('mc'));
      res.end();
    } else if (route === '/override-hook') {
      const orig = res._startBodyStream;
      res._startBodyStream = function () {
        seen.push('custom-start');
        return orig.call(this);
      };
      res.flushHeaders();
      res.write(enc.encode('hooked'));
      res.end();
    }
  });

  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const base = 'http://127.0.0.1:' + server.address().port;
  try {
    // Run flush-pipe multiple times to warm up endPlan and pin_wait epoch
    for (let i = 0; i < 12; i++) {
      const r = await fetch(base + '/flush-pipe');
      const txt = await r.text();
      assert(r.status === 200 && r.headers.get('content-type') === 'text/html; charset=utf-8' && r.headers.has('date'), 'flush-pipe headers');
      assert(txt.startsWith('chunk-0;') && txt.endsWith('chunk-25;'), 'flush-pipe body');
    }
    const r2 = await fetch(base + '/direct-write');
    assert(r2.status === 200 && r2.headers.get('x-mode') === 'direct' && await r2.text() === 'part1-part2', 'direct-write');

    const r3 = await fetch(base + '/no-headers');
    assert(r3.status === 200 && r3.headers.has('date') && await r3.text() === 'bare', 'no-headers');

    const r4 = await fetch(base + '/no-date');
    assert(r4.status === 200 && r4.headers.get('x-nodate') === '1' && await r4.text() === 'nd', 'no-date');
    assert(seen.includes('nodate:false:false'), 'sendDate=false omitted Date header');

    const r5 = await fetch(base + '/custom-status');
    assert(r5.status === 201 && r5.headers.get('x-st') === '201' && await r5.text() === 'created', 'custom-status');

    const r6 = await fetch(base + '/multi-cookie');
    assert(r6.status === 200 && r6.headers.get('x-multi') === 'a=1, b=2' && await r6.text() === 'mc', 'multi-header');

    const r7 = await fetch(base + '/override-hook');
    assert(r7.status === 200 && await r7.text() === 'hooked', 'override-hook');
    assert(seen.includes('custom-start'), 'override _startBodyStream invoked');
    assert(seen.includes('flush:true:OK:true'), 'flushHeaders set headersSent/statusMessage/Date');
    assert(seen.includes('direct:true:OK'), 'direct write set headersSent/statusMessage');
    assert(seen.includes('nohdr:true:true'), 'no-headers retry added Date');
  } finally {
    server.close();
  }
}

async function main() {
  await testWebStreams();
  await testWebFetch();
  await testNodeUrlAndHttp();
  console.log('ok');
}

main().catch((e) => {
  console.log('ERROR:', e && e.stack ? e.stack : String(e));
  throw e;
});
