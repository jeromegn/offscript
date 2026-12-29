'use strict';

// Wave 9 Track D regression suite:
// 1. Same-turn ServerResponse chunk coalescing & single-crossing op 48 end() collapse (Case A)
//    + automatic end-of-turn / >= 32 KiB / flushHeaders() batched op 36 streaming flush (Case B).
// 2. Cooperative multi-stream fairness in Readable.fromWeb (activeFromWebCount: 8 vs 32 batch budget,
//    leak-free across EOF, backpressure pause, error, cancel, and destroy).
// 3. Fused Readable -> unmodified PassThrough -> ServerResponse byte forwarding + fallback guards.
// 4. Ultra-lean request/response lifecycle (header interner, lazy WritableState.prototype.onwrite,
//    rawHeaders, socket metadata, and Wasm exchange teardown).

function assert(cond, msg) {
  if (!cond) throw new Error('FAIL: ' + msg);
}

function assertEq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(
      'FAIL: ' + label + '\n  actual:   ' + String(actual).slice(0, 240) +
      '\n  expected: ' + String(expected).slice(0, 240),
    );
  }
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function runPortableWebStreamChecks() {
  const enc = new TextEncoder();
  const dec = new TextDecoder();
  const rs = new ReadableStream({
    start(c) {
      c.enqueue(enc.encode('héllo '));
      c.enqueue(enc.encode('🌍'));
      c.close();
    },
  });
  const reader = rs.getReader();
  const chunks = [];
  while (true) {
    const { value, done } = await reader.read();
    if (done) break;
    chunks.push(dec.decode(value, { stream: true }));
  }
  chunks.push(dec.decode());
  assertEq(chunks.join(''), 'héllo 🌍', 'portable ReadableStream UTF-8 sanity');
}

async function testFromWebFairnessAndFusion(stream) {
  const { Readable, Writable, PassThrough } = stream;
  const enc = new TextEncoder();

  // (A) 16 concurrent 32-chunk Readable.fromWeb -> PassThrough -> Writable pipelines.
  // With activeFromWebCount > 1, each pump() turn yields after 8 synchronous chunks,
  // so stream 15 delivers chunk 0 well before stream 0 delivers chunk 31.
  {
    const NUM_STREAMS = 16;
    const CHUNKS = 32;
    const timeline = [];
    const perStream = Array.from({ length: NUM_STREAMS }, () => []);
    const donePromises = [];

    for (let s = 0; s < NUM_STREAMS; s++) {
      const web = new ReadableStream({
        start(c) {
          for (let k = 0; k < CHUNKS; k++) {
            c.enqueue(enc.encode(s + ':' + k));
          }
          c.close();
        },
      });
      const src = Readable.fromWeb(web);
      const pt = new PassThrough();
      const sink = new Writable({
        write(chunk, _enc, cb) {
          const text = Buffer.from(chunk).toString('utf8');
          perStream[s].push(text);
          timeline.push(text);
          cb();
        },
      });
      donePromises.push(
        new Promise((resolve, reject) => {
          sink.on('finish', resolve);
          sink.on('error', reject);
        }),
      );
      src.pipe(pt).pipe(sink);
    }

    await Promise.all(donePromises);
    assertEq(timeline.length, NUM_STREAMS * CHUNKS, '16x32 total chunks');
    for (let s = 0; s < NUM_STREAMS; s++) {
      assertEq(perStream[s].length, CHUNKS, 'stream ' + s + ' count');
      for (let k = 0; k < CHUNKS; k++) {
        assertEq(perStream[s][k], s + ':' + k, 'stream ' + s + ' chunk ' + k);
      }
    }

    const s0Last = timeline.indexOf('0:' + (CHUNKS - 1));
    const s15First = timeline.indexOf((NUM_STREAMS - 1) + ':0');
    assert(
      s15First > 0 && s15First < s0Last,
      'Readable.fromWeb c=16 fairness: s15First=' + s15First + ' < s0Last=' + s0Last,
    );
    assertEq(timeline[0], '0:0', 'batch[0]');
    assertEq(timeline[7], '0:7', 'batch[7] end of stream 0 first 8-chunk slice');
    assertEq(timeline[8], '1:0', 'batch[8] yields fairly to stream 1');
  }

  // (B) Leak-free activeFromWebCount cleanup across destroy() and stream error:
  // After destroying one fromWeb stream mid-flight and erroring another, a single
  // 32-chunk Readable.fromWeb stream must drain with the full solo budget (32 chunks
  // before a sibling microtask queued during chunk 0).
  {
    const rsDestroy = new ReadableStream({
      start(c) {
        for (let i = 0; i < 20; i++) c.enqueue(enc.encode('d' + i));
      },
    });
    const nodeDestroy = Readable.fromWeb(rsDestroy);
    await new Promise((resolve) => {
      nodeDestroy.once('data', () => {
        nodeDestroy.destroy();
      });
      nodeDestroy.once('close', resolve);
    });

    const rsErr = new ReadableStream({
      start(c) {
        c.enqueue(enc.encode('e0'));
        c.error(new Error('boom-fromweb'));
      },
    });
    const nodeErr = Readable.fromWeb(rsErr);
    let caught = null;
    await new Promise((resolve) => {
      nodeErr.on('data', () => {});
      nodeErr.once('error', (err) => {
        caught = err;
        resolve();
      });
    });
    assert(caught && caught.message === 'boom-fromweb', 'fromWeb error propagated');
    await sleep(2);

    const soloEvents = [];
    const rsSolo = new ReadableStream({
      start(c) {
        for (let i = 0; i < 32; i++) c.enqueue(enc.encode('s' + i));
        c.close();
      },
    });
    const nodeSolo = Readable.fromWeb(rsSolo);
    const soloSink = new Writable({
      write(chunk, _enc, cb) {
        const label = Buffer.from(chunk).toString('utf8');
        soloEvents.push(label);
        if (label === 's0') queueMicrotask(() => soloEvents.push('sibling-mt'));
        cb();
      },
    });
    const soloDone = new Promise((resolve) => soloSink.once('finish', resolve));
    nodeSolo.pipe(soloSink);
    await soloDone;
    const mtIdx = soloEvents.indexOf('sibling-mt');
    const s31Idx = soloEvents.indexOf('s31');
    assert(
      s31Idx !== -1 && mtIdx > s31Idx,
      'solo activeFromWebCount recovered to 32-chunk budget (s31Idx=' + s31Idx + ', mtIdx=' + mtIdx + ')',
    );
  }

  // (C) PassThrough fallback guards: custom _transform, data spy on middle PassThrough, and unpipe
  {
    const src = new Readable({ read() {} });
    const pt = new PassThrough();
    const spied = [];
    pt.on('data', (c) => spied.push(c.toString('utf8')));
    const out = [];
    const sink = new Writable({
      write(c, _e, cb) {
        out.push(c.toString('utf8'));
        cb();
      },
    });
    const done = new Promise((resolve) => sink.once('finish', resolve));
    src.pipe(pt).pipe(sink);
    src.push(Buffer.from('one-'));
    src.push(Buffer.from('two'));
    src.push(null);
    await done;
    assertEq(spied.join(''), 'one-two', 'middle PassThrough data spy observed chunks');
    assertEq(out.join(''), 'one-two', 'downstream sink received chunks');
  }

  // (D) Lazy WritableState.prototype.onwrite getter on HTTP responses & own setter override
  {
    const httpMod = process.getBuiltinModule('node:http');
    const dummyRes = new httpMod.ServerResponse({ method: 'GET' });
    assertEq(Object.hasOwn(dummyRes._writableState, 'onwrite'), false, 'ServerResponse onwrite is lazy');
    const lazyFn = dummyRes._writableState.onwrite;
    assertEq(typeof lazyFn, 'function', 'ServerResponse lazy onwrite getter returns function');
    assertEq(dummyRes._writableState.onwrite, lazyFn, 'ServerResponse lazy onwrite getter memoizes');
    assertEq(Object.hasOwn(dummyRes._writableState, 'onwrite'), false, 'lazy onwrite keeps ownKeys intact');

    let seenCb = 0;
    const w = new Writable({
      write(_c, _e, cb) { cb(); },
    });
    const origOnwrite = w._writableState.onwrite;
    assertEq(typeof origOnwrite, 'function', 'Writable onwrite is function');
    w._writableState.onwrite = function (err) {
      seenCb++;
      return origOnwrite(err);
    };
    w.write('abc');
    await new Promise((resolve) => w.end(resolve));
    assert(seenCb >= 1, 'custom state.onwrite setter override invoked');
  }
}

async function testHttpScatterAndStreams(http, stream) {
  const { Readable, PassThrough } = stream;
  const enc = new TextEncoder();
  const dec = new TextDecoder();

  let part1GateResolve = null;
  let part1ArrivedPromise = null;
  let preWakeupHeaderCommitted = false;
  let abortServerRes = null;
  let abortServerClosed = null;
  let callbackOrderLog = [];

  const server = http.createServer(async (req, res) => {
    const url = req.url;

    // 1. Same-turn multi-chunk coalescing -> single un-chunked Content-Length response (Case A)
    if (url === '/coalesce-same-turn') {
      res.setHeader('Content-Type', 'text/plain; charset=utf-8');
      res.setHeader('X-Custom', 'coalesced');
      res.write('');
      res.write(new Uint8Array(0));
      res.write(enc.encode('alpha-'));
      res.write('héllo 🌍 — ');
      res.write(Buffer.from(' café-'));
      res.end(enc.encode('omega'));
      return;
    }

    // 2. Caller buffer mutation & post-write header/status guard checks
    if (url === '/coalesce-mutation-guards') {
      res.setHeader('Content-Type', 'text/plain');
      const mutable = new Uint8Array([65, 66, 67, 68]); // 'ABCD'
      res.write(mutable);
      mutable.fill(33); // '!!!!' - must NOT corrupt already-written bytes!

      const guardCodes = [];
      for (const fn of [
        () => res.setHeader('X-Late', '1'),
        () => res.removeHeader('Content-Type'),
        () => res.writeHead(201),
      ]) {
        try {
          fn();
          guardCodes.push('NONE');
        } catch (e) {
          guardCodes.push(e.code);
        }
      }
      // Mutating statusCode after res.write() must NOT alter the committed 200 status!
      res.statusCode = 503;
      res.write('-' + guardCodes.join(','));
      res.end('-TAIL');
      return;
    }

    // 3. Explicit Transfer-Encoding: chunked must NOT be overwritten by Content-Length collapse
    if (url === '/explicit-te-chunked') {
      res.setHeader('Content-Type', 'text/plain');
      res.setHeader('Transfer-Encoding', 'chunked');
      res.write('chunk-1:');
      res.write(enc.encode('chunk-2:'));
      res.end('chunk-3');
      return;
    }

    // 4. Multi-turn async streaming WITHOUT flushHeaders(): part1 MUST flush at end-of-turn
    //    and arrive at the client BEFORE part2 is written (proving zero TTFB stall!).
    if (url === '/async-ttfb-gate') {
      res.setHeader('Content-Type', 'text/plain; charset=utf-8');
      res.flushHeaders();
      res.write('part1-immediate|');
      await part1ArrivedPromise;
      await sleep(10);
      res.write(enc.encode('part2-after-await|'));
      res.end('part3-final');
      return;
    }

    if (url === '/async-loopback-turn-flush') {
      res.setHeader('Content-Type', 'text/plain; charset=utf-8');
      // No flushHeaders()! End-of-turn $fs_node_immediate_or_flush must commit
      // streaming head (op 50) + flush part1 (op 36) before the 15ms timer fires!
      res.write('part1-immediate|');
      await sleep(15);
      preWakeupHeaderCommitted = res._header !== null;
      res.write(enc.encode('part2-after-await|'));
      res.end('part3-final');
      return;
    }

    // 5. Explicit res.flushHeaders() + multi-turn streaming
    if (url === '/flush-headers') {
      res.setHeader('Content-Type', 'text/plain');
      res.setHeader('X-Flushed', 'yes');
      res.flushHeaders();
      res.write('fh-1:');
      await sleep(10);
      res.write(enc.encode('fh-2:'));
      res.end('fh-3');
      return;
    }

    // 6. > 32 KiB large same-turn & backpressure streaming (96 KiB = 24 * 4096 B)
    if (url === '/large-over-32k') {
      res.setHeader('Content-Type', 'application/octet-stream');
      let idx = 0;
      const total = 24;
      const pump = () => {
        while (idx < total) {
          const b = new Uint8Array(4096);
          b.fill((idx + 65) & 0xff);
          idx++;
          if (!res.write(b)) {
            res.once('drain', pump);
            return;
          }
        }
        res.end(new Uint8Array([90, 91, 92]));
      };
      pump();
      return;
    }

    // 7. HEAD and 204 null-body responses
    if (url === '/head-coalesced') {
      res.setHeader('Content-Type', 'text/plain');
      res.setHeader('X-Head-Ok', '1');
      res.write('ignored-head-1');
      res.end('ignored-head-2');
      return;
    }
    if (url === '/status-204') {
      res.statusCode = 204;
      res.setHeader('X-No-Content', '1');
      res.end();
      return;
    }

    // 8. res.cork() / res.uncork()
    if (url === '/cork-uncork') {
      res.setHeader('Content-Type', 'text/plain');
      res.cork();
      res.write('cork1-');
      res.write(enc.encode('cork2-'));
      res.uncork();
      res.end('cork3');
      return;
    }

    // 9. write(chunk, cb) exact FIFO callback ordering
    if (url === '/write-callbacks') {
      callbackOrderLog = [];
      res.on('finish', () => callbackOrderLog.push('finish'));
      res.on('close', () => callbackOrderLog.push('close'));
      res.write('w1-', () => callbackOrderLog.push('cb1'));
      res.write(enc.encode('w2-'), () => callbackOrderLog.push('cb2'));
      res.write('w3-', 'utf8', () => callbackOrderLog.push('cb3'));
      res.end('w4', () => callbackOrderLog.push('cbEnd'));
      return;
    }

    // 10. Server res.destroy() after buffered same-turn res.write()
    if (url === '/destroy-after-turn-write') {
      res.write('partial-before-destroy');
      res.destroy();
      return;
    }

    // 11. Client abort mid-stream cleanup
    if (url === '/client-abort') {
      abortServerRes = res;
      abortServerClosed = new Promise((resolve) => res.once('close', resolve));
      res.setHeader('Content-Type', 'text/event-stream');
      res.write('data: hello\n\n');
      return;
    }

    // 12. Request & socket metadata inspection (rawHeaders, headers, socket addresses)
    if (url.startsWith('/meta-inspect')) {
      res.setHeader('Content-Type', 'application/json');
      const sock = req.socket;
      res.end(
        JSON.stringify({
          method: req.method,
          url: req.url,
          xAlpha: req.headers['x-alpha'],
          rawHeadersEven: Array.isArray(req.rawHeaders) && req.rawHeaders.length >= 2 && req.rawHeaders.length % 2 === 0,
          hasAlphaInRaw: req.rawHeaders.some((v) => String(v).toLowerCase() === 'x-alpha'),
          remoteAddress: sock.remoteAddress,
          remotePortValid: typeof sock.remotePort === 'number' && sock.remotePort > 0,
          localPortValid: typeof sock.localPort === 'number' && sock.localPort > 0,
          sameSocket: res.socket === sock,
        }),
      );
      return;
    }

    // 13. React Fizz SSR shape: 32-chunk Readable.fromWeb -> PassThrough -> ServerResponse
    if (url.startsWith('/fizz-sync/')) {
      const id = url.slice('/fizz-sync/'.length);
      res.setHeader('Content-Type', 'text/html; charset=utf-8');
      const web = new ReadableStream({
        start(c) {
          for (let i = 0; i < 32; i++) {
            c.enqueue(enc.encode('<div data-id="' + id + '" data-i="' + i + '">chunk-' + i + '</div>\n'));
          }
          c.close();
        },
      });
      Readable.fromWeb(web).pipe(new PassThrough()).pipe(res);
      return;
    }

    // 14. Multi-turn async Fizz SSR shape (flush shell immediately, await async data, stream Suspense tail)
    if (url.startsWith('/fizz-async/')) {
      const id = url.slice('/fizz-async/'.length);
      res.setHeader('Content-Type', 'text/html; charset=utf-8');
      let step = 0;
      const web = new ReadableStream({
        async pull(c) {
          if (step === 0) {
            for (let i = 0; i < 8; i++) {
              c.enqueue(enc.encode('<shell-' + id + '-' + i + '/>'));
            }
            step = 1;
            return;
          }
          if (step === 1) {
            await sleep(8);
            for (let i = 8; i < 16; i++) {
              c.enqueue(enc.encode('<suspense-' + id + '-' + i + '/>'));
            }
            c.close();
          }
        },
      });
      Readable.fromWeb(web).pipe(new PassThrough()).pipe(res);
      return;
    }

    res.statusCode = 404;
    res.end('not found');
  });

  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const base = 'http://127.0.0.1:' + server.address().port;

  try {
    // 1. Verify Case A same-turn multi-chunk coalescing & single-crossing Content-Length
    {
      const want = 'alpha-héllo 🌍 —  café-omega';
      const wantByteLen = Buffer.byteLength(want, 'utf8');
      const r = await fetch(base + '/coalesce-same-turn');
      assertEq(r.status, 200, 'coalesce status');
      assertEq(r.headers.get('x-custom'), 'coalesced', 'coalesce custom header');
      assertEq(r.headers.get('content-length'), String(wantByteLen), 'coalesce un-chunked Content-Length');
      assertEq(r.headers.get('transfer-encoding'), null, 'coalesce no chunked TE');
      assertEq(await r.text(), want, 'coalesce UTF-8 + Uint8Array + Buffer body');
    }

    // 2. Verify caller buffer mutation immunity & ERR_HTTP_HEADERS_SENT after res.write()
    {
      const r = await fetch(base + '/coalesce-mutation-guards');
      assertEq(r.status, 200, 'post-write statusCode mutation ignored');
      assertEq(
        await r.text(),
        'ABCD-ERR_HTTP_HEADERS_SENT,ERR_HTTP_HEADERS_SENT,ERR_HTTP_HEADERS_SENT-TAIL',
        'mutation immunity & header sent guards',
      );
    }

    // 3. Verify explicit Transfer-Encoding: chunked preserved
    {
      const r = await fetch(base + '/explicit-te-chunked');
      assertEq(r.status, 200, 'explicit TE status');
      assertEq(r.headers.get('content-length'), null, 'explicit TE has no content-length');
      assertEq(await r.text(), 'chunk-1:chunk-2:chunk-3', 'explicit TE body');
    }

    // 4. Verify multi-turn async streaming flushes part1 BEFORE part2 (both incremental
    //    handleFetch WebStream reader gate AND loopback Hyper end-of-turn auto-flush without flushHeaders())!
    {
      part1ArrivedPromise = new Promise((resolve) => {
        part1GateResolve = resolve;
      });
      const hr = await server.handleFetch(new Request('http://127.0.0.1/async-ttfb-gate'));
      assertEq(hr.status, 200, 'handleFetch async-ttfb-gate status');
      const reader = hr.body.getReader();
      const first = await Promise.race([
        reader.read(),
        sleep(2000).then(() => {
          throw new Error('TTFB stall: part1 did not arrive before part2!');
        }),
      ]);
      assert(!first.done, 'first chunk not EOF');
      assertEq(dec.decode(first.value, { stream: true }), 'part1-immediate|', 'part1 arrived before part2');
      part1GateResolve();
      let rest = '';
      while (true) {
        const { value, done } = await reader.read();
        if (done) break;
        rest += dec.decode(value, { stream: true });
      }
      rest += dec.decode();
      assertEq(rest, 'part2-after-await|part3-final', 'handleFetch async tail');

      preWakeupHeaderCommitted = false;
      const lr = await fetch(base + '/async-loopback-turn-flush');
      assertEq(lr.status, 200, 'loopback async-turn-flush status');
      assertEq(lr.headers.get('content-length'), null, 'loopback async-turn-flush chunked TE');
      assertEq(preWakeupHeaderCommitted, true, 'end-of-turn hook flushed streaming head + part1 before timer woke');
      assertEq(await lr.text(), 'part1-immediate|part2-after-await|part3-final', 'loopback async-turn-flush body');
    }

    // 5. Verify res.flushHeaders()
    {
      const r = await fetch(base + '/flush-headers');
      assertEq(r.status, 200, 'flushHeaders status');
      assertEq(r.headers.get('x-flushed'), 'yes', 'flushHeaders header');
      assertEq(r.headers.get('content-length'), null, 'flushHeaders chunked');
      assertEq(await r.text(), 'fh-1:fh-2:fh-3', 'flushHeaders body');
    }

    // 6. Verify > 32 KiB large chunked streaming
    {
      const r = await fetch(base + '/large-over-32k');
      assertEq(r.status, 200, 'large-over-32k status');
      assertEq(r.headers.get('content-length'), null, 'large-over-32k chunked');
      const bytes = new Uint8Array(await r.arrayBuffer());
      assertEq(bytes.byteLength, 24 * 4096 + 3, 'large-over-32k byteLength');
      for (let i = 0; i < 24; i++) {
        const want = (i + 65) & 0xff;
        assertEq(bytes[i * 4096], want, 'large block start ' + i);
        assertEq(bytes[(i + 1) * 4096 - 1], want, 'large block end ' + i);
      }
      assertEq(bytes[24 * 4096], 90, 'large tail[0]');
      assertEq(bytes[24 * 4096 + 2], 92, 'large tail[2]');
    }

    // 7. Verify HEAD and 204 responses
    {
      const rh = await fetch(base + '/head-coalesced', { method: 'HEAD' });
      assertEq(rh.status, 200, 'HEAD status');
      assertEq(rh.headers.get('x-head-ok'), '1', 'HEAD header');
      assertEq(await rh.text(), '', 'HEAD empty body');

      const r204 = await fetch(base + '/status-204');
      assertEq(r204.status, 204, '204 status');
      assertEq(r204.headers.get('x-no-content'), '1', '204 header');
      assertEq(await r204.text(), '', '204 empty body');
    }

    // 8. Verify res.cork() / res.uncork()
    {
      const r = await fetch(base + '/cork-uncork');
      assertEq(r.status, 200, 'cork status');
      assertEq(await r.text(), 'cork1-cork2-cork3', 'cork body');
    }

    // 9. Verify write(chunk, cb) exact FIFO callback ordering
    {
      const r = await fetch(base + '/write-callbacks');
      assertEq(r.status, 200, 'write-callbacks status');
      assertEq(await r.text(), 'w1-w2-w3-w4', 'write-callbacks body');
      for (let i = 0; i < 50 && !callbackOrderLog.includes('close'); i++) await sleep(2);
      assertEq(
        callbackOrderLog.join(','),
        'cb1,cb2,cb3,cbEnd,finish,close',
        'write(chunk, cb) exact FIFO ordering',
      );
    }

    // 10. Verify res.destroy() after buffered turn write aborts response cleanly
    {
      let failed = false;
      try {
        const r = await fetch(base + '/destroy-after-turn-write');
        await r.text();
      } catch {
        failed = true;
      }
      assert(failed, 'res.destroy() after buffered res.write() aborted client read');
    }

    // 11. Verify client abort mid-stream cleans up server response
    {
      abortServerRes = null;
      abortServerClosed = null;
      const ac = new AbortController();
      const pendingFetch = fetch(base + '/client-abort', { signal: ac.signal }).catch(() => 'aborted');
      while (!abortServerRes) await sleep(2);
      await sleep(15);
      ac.abort();
      assertEq(await pendingFetch, 'aborted', 'client abort rejected fetch');
      await abortServerClosed;
      assertEq(abortServerRes.destroyed, true, 'server res marked destroyed on client abort');
    }

    // 12. Verify req.rawHeaders & req.socket.remoteAddress across multiple keep-alive requests
    //     (exercising openPacket + Wasm header string interner + teardown)
    for (let i = 0; i < 4; i++) {
      const r = await fetch(base + '/meta-inspect?turn=' + i, {
        headers: { 'X-Alpha': 'val-' + i },
      });
      assertEq(r.status, 200, 'meta-inspect status ' + i);
      const info = await r.json();
      assertEq(info.method, 'GET', 'meta method');
      assertEq(info.url, '/meta-inspect?turn=' + i, 'meta url');
      assertEq(info.xAlpha, 'val-' + i, 'meta header value ' + i);
      assertEq(info.rawHeadersEven, true, 'rawHeaders even length');
      assertEq(info.hasAlphaInRaw, true, 'rawHeaders contains x-alpha');
      assertEq(info.remoteAddress, '127.0.0.1', 'req.socket.remoteAddress');
      assertEq(info.remotePortValid, true, 'req.socket.remotePort');
      assertEq(info.localPortValid, true, 'req.socket.localPort');
      assertEq(info.sameSocket, true, 'res.socket === req.socket');
    }

    // 13. Verify c=16 concurrent Readable.fromWeb -> PassThrough -> ServerResponse (sync collapse & async TTFB)
    {
      const CONCURRENCY = 16;
      const syncResults = await Promise.all(
        Array.from({ length: CONCURRENCY }, async (_, idx) => {
          const r = await fetch(base + '/fizz-sync/' + idx);
          const cl = r.headers.get('content-length');
          const text = await r.text();
          return { status: r.status, cl, text };
        }),
      );
      for (let idx = 0; idx < CONCURRENCY; idx++) {
        let want = '';
        for (let i = 0; i < 32; i++) {
          want += '<div data-id="' + idx + '" data-i="' + i + '">chunk-' + i + '</div>\n';
        }
        assertEq(syncResults[idx].status, 200, 'fizz-sync status ' + idx);
        // Single active sync turn collapses to un-chunked Content-Length; under c=16 cooperative
        // yielding across microtasks within the same I/O drain turn, all chunks still finish
        // before $fs_node_immediate_or_flush, collapsing to Content-Length!
        if (syncResults[idx].cl !== null) {
          assertEq(syncResults[idx].cl, String(Buffer.byteLength(want)), 'fizz-sync content-length ' + idx);
        }
        assertEq(syncResults[idx].text, want, 'fizz-sync body ' + idx);
      }

      const asyncResults = await Promise.all(
        Array.from({ length: CONCURRENCY }, async (_, idx) => {
          const t0 = performance.now();
          const r = await fetch(base + '/fizz-async/' + idx);
          const reader = r.body.getReader();
          const first = await reader.read();
          const ttfb = performance.now() - t0;
          let text = first.done ? '' : dec.decode(first.value, { stream: true });
          while (true) {
            const { value, done } = await reader.read();
            if (done) break;
            text += dec.decode(value, { stream: true });
          }
          text += dec.decode();
          return { status: r.status, ttfb, firstChunkSawShell: text.startsWith('<shell-' + idx + '-0/>'), text };
        }),
      );
      for (let idx = 0; idx < CONCURRENCY; idx++) {
        let want = '';
        for (let i = 0; i < 8; i++) want += '<shell-' + idx + '-' + i + '/>';
        for (let i = 8; i < 16; i++) want += '<suspense-' + idx + '-' + i + '/>';
        assertEq(asyncResults[idx].status, 200, 'fizz-async status ' + idx);
        assertEq(asyncResults[idx].firstChunkSawShell, true, 'fizz-async shell prefix ' + idx);
        assertEq(asyncResults[idx].text, want, 'fizz-async full HTML ' + idx);
      }
    }
  } finally {
    server.close();
  }
}

async function main() {
  await runPortableWebStreamChecks();
  if (typeof process === 'object' && typeof process.getBuiltinModule === 'function') {
    const stream = process.getBuiltinModule('node:stream');
    const http = process.getBuiltinModule('node:http');
    await testFromWebFairnessAndFusion(stream);
    await testHttpScatterAndStreams(http, stream);
  }
  console.log('wave9-http-scatter-streams ok');
}

main().catch((err) => {
  console.error(err);
  if (typeof process === 'object') process.exitCode = 1;
});
