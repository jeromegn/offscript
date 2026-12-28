'use strict';

// Wave 6 Track C regression tests: Node stream & http hot-path optimizations.
// Verifies Readable/PassThrough/Transform/Writable fast paths and node:http
// keep-alive headers, validation, event ordering, and teardown semantics.

function assert(cond, msg) {
  if (!cond) throw new Error('FAIL: ' + msg);
}

async function runNodeTests() {
  const http = process.getBuiltinModule('node:http');
  const stream = process.getBuiltinModule('node:stream');
  const { Readable, Writable, Transform, PassThrough, Stream } = stream;

  // 1. Stream._isUint8Array fast path
  {
    assert(Stream._isUint8Array(new Uint8Array(4)) === true, 'Uint8Array');
    assert(Stream._isUint8Array(Buffer.from('abc')) === true, 'Buffer');
    assert(Stream._isUint8Array(new Int16Array(2)) === false, 'Int16Array');
    assert(Stream._isUint8Array(new DataView(new ArrayBuffer(4))) === false, 'DataView');
    assert(Stream._isUint8Array('str') === false, 'string');
    assert(Stream._isUint8Array(null) === false, 'null');
    assert(Stream._isUint8Array(undefined) === false, 'undefined');
    assert(Stream._isUint8Array({}) === false, 'plain object');
  }

  // 2. Readable flowing 'data' with Buffer, Uint8Array, string + removeListener('data')
  {
    const chunks = [];
    const r = new Readable({
      read() {},
    });
    const onData = (c) => chunks.push(c.toString('utf8'));
    r.on('data', onData);
    r.push(Buffer.from('buf-'));
    r.push(new Uint8Array([117, 56, 45])); // 'u8-'
    r.push('str');
    await new Promise((resolve) => process.nextTick(resolve));
    r.removeListener('data', onData);
    assert(r.listenerCount('data') === 0, 'data listener removed');
    r.push('-buffered');
    assert(chunks.join('') === 'buf-u8-str', 'stopped emitting after removeListener: ' + chunks.join(''));
    const late = [];
    r.on('data', (c) => late.push(c.toString('utf8')));
    r.push(null);
    await new Promise((resolve) => r.on('end', resolve));
    assert(late.join('') === '-buffered', 're-attached data got buffered chunk: ' + late.join(''));
  }

  // 3. Readable paused 'readable' + .read(n) + .read()
  {
    const r = new Readable({ read() {} });
    r.push(Buffer.from('abcdef'));
    r.push(Buffer.from('ghij'));
    r.push(null);
    const parts = [];
    await new Promise((resolve) => {
      r.on('readable', () => {
        let c;
        if (parts.length === 0) {
          c = r.read(3);
          if (c) parts.push(c.toString());
        }
        while ((c = r.read()) !== null) parts.push(c.toString());
      });
      r.on('end', resolve);
    });
    assert(parts.join('|') === 'abc|defghij', 'paused readable parts: ' + parts.join('|'));
  }

  // 4. Readable object mode + PassThrough + Transform with _flush + overridden _transform
  {
    const objSrc = new Readable({
      objectMode: true,
      read() {},
    });
    const pt = new PassThrough({ objectMode: true });
    const tx = new Transform({
      objectMode: true,
      transform(chunk, _enc, cb) { cb(null, chunk * 2); },
      flush(cb) { this.push(999); cb(); },
    });
    const out = [];
    objSrc.pipe(pt).pipe(tx);
    tx.on('data', (v) => out.push(v));
    const done = new Promise((resolve) => tx.on('end', resolve));
    objSrc.push(1);
    objSrc.push(2);
    objSrc.push(3);
    objSrc.push(null);
    await done;
    assert(out.join(',') === '2,4,6,999', 'objectMode pipe: ' + out.join(','));

    // PassThrough with overridden _transform falls back properly
    const customPt = new PassThrough();
    customPt._transform = function (chunk, _enc, cb) {
      cb(null, Buffer.from(chunk.toString().toUpperCase()));
    };
    const upper = [];
    customPt.on('data', (c) => upper.push(c.toString()));
    const customDone = new Promise((resolve) => customPt.on('end', resolve));
    customPt.write('hello ');
    customPt.end('world');
    await customDone;
    assert(upper.join('') === 'HELLO WORLD', 'overridden PassThrough._transform: ' + upper.join(''));
  }

  // 5. Multi-chunk backpressure + 'drain' through PassThrough -> slow Writable
  {
    let drainCount = 0;
    const received = [];
    const pt = new PassThrough({ highWaterMark: 16 });
    const sink = new Writable({
      highWaterMark: 16,
      write(chunk, _enc, cb) {
        received.push(chunk.toString());
        setTimeout(cb, 1);
      },
    });
    sink.on('drain', () => { drainCount++; });
    pt.pipe(sink);
    const finished = new Promise((resolve) => sink.on('finish', resolve));
    let sawBackpressure = false;
    for (let i = 0; i < 12; i++) {
      const ok = pt.write(Buffer.from('chunk-' + String(i).padStart(2, '0') + ';'));
      if (!ok) sawBackpressure = true;
    }
    pt.end();
    await finished;
    assert(sawBackpressure, 'expected backpressure on small highWaterMark');
    assert(drainCount > 0, 'expected drain event');
    assert(received.length === 12 && received[0] === 'chunk-00;' && received[11] === 'chunk-11;',
      'all 12 backpressure chunks delivered');
  }

  // 6. Subclassed Stream.prototype.on / custom listenerCount + destroy() & 'close' ordering
  {
    let customOnCalls = 0;
    const origOn = Stream.prototype.on;
    Stream.prototype.on = function (ev, fn) {
      customOnCalls++;
      return origOn.call(this, ev, fn);
    };
    try {
      const r = new Readable({ read() {} });
      r.on('data', () => {});
      r.destroy();
    } finally {
      Stream.prototype.on = origOn;
    }
    assert(customOnCalls === 1, 'Stream.prototype.on hook respected, got ' + customOnCalls);

    const events = [];
    const r = new Readable({ read() {} });
    const origEmit = r.emit;
    r.emit = function (ev, ...args) {
      events.push('emit:' + String(ev));
      return origEmit.call(this, ev, ...args);
    };
    r.destroy();
    await new Promise((resolve) => setTimeout(resolve, 10));
    assert(r.closed === true, 'r.closed true after destroy');
    assert(events.includes('emit:close'), 'custom emit observed close even with no listeners');
  }

  // 7. Outgoing header validation & String.prototype guard fallback
  {
    const res = new http.ServerResponse({ method: 'GET' });
    res.setHeader('Content-Type', 'application/json');
    res.setHeader('X-Count', 42);
    res.appendHeader('Set-Cookie', 'a=1');
    res.appendHeader('Set-Cookie', 'b=2');
    assert(res.getHeader('content-type') === 'application/json', 'setHeader lowercased');
    assert(res.getHeader('x-count') === 42, 'numeric header stored');
    assert(res.getHeader('set-cookie').join(';') === 'a=1;b=2', 'appendHeader merged');

    const catchCode = (fn) => {
      try { fn(); return 'ok'; } catch (e) { return e.code; }
    };
    assert(catchCode(() => res.setHeader('', 'v')) === 'ERR_INVALID_HTTP_TOKEN', 'empty header name');
    assert(catchCode(() => res.setHeader('Bad Name', 'v')) === 'ERR_INVALID_HTTP_TOKEN', 'space in name');
    assert(catchCode(() => res.setHeader('X-Bad', undefined)) === 'ERR_HTTP_INVALID_HEADER_VALUE', 'undefined value');
    assert(catchCode(() => res.setHeader('X-Bad', 'a\r\nb')) === 'ERR_INVALID_CHAR', 'CRLF in value');
    assert(catchCode(() => res.appendHeader('Bad Name', 'v')) === 'ERR_INVALID_HTTP_TOKEN', 'append invalid name');
    assert(catchCode(() => res.appendHeader('X-Bad', 'a\nb')) === 'ERR_INVALID_CHAR', 'append invalid char');

    // Patch String.prototype.charCodeAt and verify fallback catches it
    const origCharCodeAt = String.prototype.charCodeAt;
    String.prototype.charCodeAt = () => 0;
    let patchedCode;
    try {
      patchedCode = catchCode(() => res.setHeader('X-Valid', 'v'));
    } finally {
      String.prototype.charCodeAt = origCharCodeAt;
    }
    assert(patchedCode === 'ERR_INVALID_HTTP_TOKEN', 'patched charCodeAt observed: ' + patchedCode);
  }

  // 8. IncomingMessage headers edge cases (duplicates, cookie, set-cookie, single-value, joinDuplicateHeaders)
  {
    const makeReq = (lines, join) => {
      const req = new http.IncomingMessage(null);
      if (join) req.joinDuplicateHeaders = true;
      req._addHeaderLines(lines, lines.length);
      return req;
    };
    const r1 = makeReq([
      'Host', 'example.com', 'host', 'ignored.com',
      'Content-Type', 'text/plain', 'content-type', 'text/html',
      'Cookie', 'a=1', 'cookie', 'b=2',
      'Set-Cookie', 's=1', 'Set-Cookie', 's=2',
      'X-Custom', 'v1', 'x-custom', 'v2',
    ], false);
    const h1 = r1.headers;
    assert(r1.headers === h1, 'repeated req.headers returns same object');
    assert(h1.host === 'example.com', 'single-value host drop');
    assert(h1['content-type'] === 'text/plain', 'single-value content-type drop');
    assert(h1.cookie === 'a=1; b=2', 'cookie semicolon join');
    assert(h1['set-cookie'].join('|') === 's=1|s=2', 'set-cookie array');
    assert(h1['x-custom'] === 'v1, v2', 'custom comma join');

    const r2 = makeReq(['Host', 'a', 'host', 'b', 'Content-Type', 'x', 'content-type', 'y'], true);
    assert(r2.headers.host === 'a, b', 'joinDuplicateHeaders host');
    assert(r2.headers['content-type'] === 'x, y', 'joinDuplicateHeaders content-type');
  }

  // 9. Live HTTP keep-alive server: JSON (endInOneStep), streaming PassThrough HTML,
  //    dual request listeners, and finish/close event ordering.
  {
    const orderLogs = [];
    const dualHits = [];
    let closedNoListenerPair = null;

    const server = http.createServer((req, res) => {
      dualHits.push('L1:' + req.url);
    });
    server.on('request', (req, res) => {
      dualHits.push('L2:' + req.url);
      if (req.url === '/json') {
        res.setHeader('Content-Type', 'application/json; charset=utf-8');
        res.setHeader('X-Echo-Host', req.headers.host || '');
        res.setHeader('X-Echo-Custom', req.headers['x-multi'] || '');
        res.end(JSON.stringify({ ok: true, method: req.method, cookie: req.headers.cookie || '' }));
      } else if (req.url === '/stream-html') {
        res.setHeader('Content-Type', 'text/html; charset=utf-8');
        const src = new Readable({ read() {} });
        const pt = new PassThrough();
        src.pipe(pt).pipe(res);
        for (let i = 0; i < 8; i++) src.push(Buffer.from('<p>' + i + '</p>'));
        src.push(null);
      } else if (req.url === '/events-both') {
        const log = [];
        res.on('finish', () => log.push('finish'));
        res.on('close', () => {
          log.push('res-close');
          process.nextTick(() => log.push('after-res-tick'));
        });
        req.on('close', () => {
          log.push('req-close');
          orderLogs.push(log);
        });
        res.setHeader('Content-Type', 'text/plain');
        res.end('both');
      } else if (req.url === '/events-req-only') {
        const log = [];
        res.on('finish', () => log.push('finish'));
        req.on('close', () => {
          log.push('req-close:' + res.closed);
          orderLogs.push(log);
        });
        res.end('req-only');
      } else if (req.url === '/no-close-listeners') {
        closedNoListenerPair = { req, res };
        res.setHeader('Content-Type', 'text/plain');
        res.end('quiet');
      }
    });

    await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
    const base = 'http://127.0.0.1:' + server.address().port;
    try {
      // Warmup + keep-alive JSON requests (triggers openPacket + endInOneStep)
      for (let i = 0; i < 3; i++) {
        const r = await fetch(base + '/json', {
          headers: [['x-multi', 'a'], ['x-multi', 'b'], ['cookie', 'k=1']],
        });
        const text = await r.text();
        assert(r.status === 200, 'json status');
        assert(r.headers.get('x-echo-custom') === 'a, b', 'duplicate header echo: ' + r.headers.get('x-echo-custom'));
        const parsed = JSON.parse(text);
        assert(parsed.ok === true && parsed.method === 'GET' && parsed.cookie === 'k=1', 'json payload: ' + text);
      }

      // Streaming HTML via Readable -> PassThrough -> ServerResponse
      const htmlRes = await fetch(base + '/stream-html');
      const html = await htmlRes.text();
      let expectedHtml = '';
      for (let i = 0; i < 8; i++) expectedHtml += '<p>' + i + '</p>';
      assert(html === expectedHtml, 'streamed html: ' + html);

      // Event order checks
      assert(await (await fetch(base + '/events-both')).text() === 'both', 'events-both body');
      assert(await (await fetch(base + '/events-req-only')).text() === 'req-only', 'events-req-only body');
      assert(await (await fetch(base + '/no-close-listeners')).text() === 'quiet', 'no-close-listeners body');

      // Allow nextTick close handlers to settle
      for (let i = 0; i < 50 && (!closedNoListenerPair || !closedNoListenerPair.req.closed || orderLogs.length < 2); i++) {
        await new Promise((resolve) => setTimeout(resolve, 2));
      }
      await new Promise((resolve) => setTimeout(resolve, 5));

      assert(orderLogs.length === 2, 'expected 2 order logs, got ' + orderLogs.length);
      assert(orderLogs[0].join(',') === 'finish,res-close,req-close,after-res-tick',
        'events-both order: ' + orderLogs[0].join(','));
      assert(orderLogs[1].join(',') === 'finish,req-close:true',
        'events-req-only order: ' + orderLogs[1].join(','));
      assert(closedNoListenerPair.res.closed === true && closedNoListenerPair.req.closed === true,
        'no-close-listeners closed flags set');
      assert(dualHits[0] === 'L1:/json' && dualHits[1] === 'L2:/json',
        'dual request listeners ran in order: ' + dualHits.slice(0, 2).join(','));
    } finally {
      server.close();
    }
  }
}

async function main() {
  if (typeof process === 'object' && typeof process.getBuiltinModule === 'function') {
    await runNodeTests();
  }
  console.log('wave6-http-stream-fastpaths ok');
}

main().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
