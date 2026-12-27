// Streaming HTTP response coalescing, bounded byte-credit window, _writev,
// zero-JSON streaming headers, and ReadableStream.pipeTo fast path.
// The plain script runner checks compilation; `offscript run --node` executes
// the full loopback server suite.
const builtin = typeof process === 'object' && process.getBuiltinModule;
const http = builtin && process.getBuiltinModule('node:http');

function check(label, got, want) {
  if (got !== want) throw new Error(label + '\n got ' + got + '\nwant ' + want);
}

const enc = new TextEncoder();
const dec = new TextDecoder();

async function main() {
  let midStreamRes = null;
  let midStreamClosed = null;

  const server = http.createServer((req, res) => {
    const url = req.url;

    // (a) 30-chunk ReadableStream.pipeTo -> WritableStream -> flushHeaders + write + end
    if (url === '/pipe30') {
      res.setHeader('Content-Type', 'text/html; charset=utf-8');
      res.setHeader('X-Stream-Mode', 'pipe30');
      const stream = new ReadableStream({
        start(controller) {
          for (let i = 0; i < 30; i++) {
            controller.enqueue(enc.encode('<chunk-' + i + '>' + 'x'.repeat(200 + (i % 17)) + '</chunk-' + i + '>\n'));
          }
          controller.close();
        },
      });
      let started = false;
      const sink = new WritableStream({
        write(chunk) {
          if (!started) {
            started = true;
            res.flushHeaders();
          }
          if (!res.write(chunk)) {
            return new Promise((resolve) => res.once('drain', resolve));
          }
        },
        close() {
          res.end();
        },
        abort(err) {
          if (!res.destroyed) res.destroy(err);
        },
      });
      stream.pipeTo(sink).catch(() => {
        if (!res.destroyed) res.destroy();
      });
      return;
    }

    // (b) res.cork() / res.uncork() _writev batching (streaming + mixed types)
    if (url === '/cork-stream') {
      res.writeHead(200, { 'Content-Type': 'text/plain; charset=utf-8', 'X-Cork': '1' });
      res.flushHeaders();
      res.cork();
      for (let i = 0; i < 16; i++) {
        res.write(i % 2 === 0 ? enc.encode('B' + i + ':') : ('S' + i + ':'));
      }
      res.uncork();
      res.end('END');
      return;
    }

    if (url === '/cork-single') {
      res.setHeader('Content-Type', 'text/plain');
      res.cork();
      res.write('alpha-');
      res.write(enc.encode('beta-'));
      res.write(Buffer.from('gamma'));
      res.end();
      return;
    }

    // (c) SSE immediate delivery without res.end()
    if (url === '/sse') {
      res.writeHead(200, {
        'Content-Type': 'text/event-stream',
        'Cache-Control': 'no-cache',
      });
      res.flushHeaders();
      res.write('data: first-event\n\n');
      const timer = setTimeout(() => {
        if (!res.destroyed) {
          res.write('data: second-event\n\n');
          res.end();
        }
      }, 40);
      res.once('close', () => clearTimeout(timer));
      return;
    }

    // (d) Large streaming write > 256 KiB exercising backpressure & 'drain'
    if (url === '/large') {
      res.writeHead(200, { 'Content-Type': 'application/octet-stream' });
      res.flushHeaders();
      const totalChunks = 40; // 40 * 8 KiB = 320 KiB
      let i = 0;
      const pump = () => {
        while (i < totalChunks) {
          const buf = new Uint8Array(8192);
          buf.fill((i + 1) & 0xff);
          i++;
          if (!res.write(buf)) {
            res.once('drain', pump);
            return;
          }
        }
        res.end();
      };
      pump();
      return;
    }

    // (d2) Large 64 KiB single-chunk writes (512 KiB total) exercising retry/drain
    if (url === '/large64k') {
      res.writeHead(200, { 'Content-Type': 'application/octet-stream' });
      res.flushHeaders();
      const totalChunks = 8; // 8 * 64 KiB = 512 KiB
      let i = 0;
      const pump = () => {
        while (i < totalChunks) {
          const buf = new Uint8Array(65536);
          buf.fill((i + 10) & 0xff);
          i++;
          if (!res.write(buf)) {
            res.once('drain', pump);
            return;
          }
        }
        res.end();
      };
      pump();
      return;
    }

    // (e) Client disconnect / AbortController mid-stream cleanup
    if (url === '/abort-mid') {
      res.writeHead(200, { 'Content-Type': 'text/event-stream' });
      res.flushHeaders();
      midStreamRes = res;
      midStreamClosed = new Promise((resolve) => res.once('close', resolve));
      res.write('data: opening\n\n');
      const timer = setInterval(() => {
        if (res.destroyed) {
          clearInterval(timer);
          return;
        }
        res.write('data: tick\n\n');
      }, 25);
      res.once('close', () => clearInterval(timer));
      return;
    }

    // (f) Concurrent streaming responses sharing worker coalescing buffer
    if (url.startsWith('/concurrent/')) {
      const tag = url.slice('/concurrent/'.length);
      res.setHeader('Content-Type', 'text/plain; charset=utf-8');
      res.flushHeaders();
      let step = 0;
      const sendNext = () => {
        if (res.destroyed) return;
        for (let k = 0; k < 4; k++) {
          res.write(enc.encode('[' + tag + ':' + step + ']'));
          step++;
        }
        if (step >= 20) {
          res.end();
        } else {
          setTimeout(sendNext, 2);
        }
      };
      sendNext();
      return;
    }

    res.statusCode = 404;
    res.end('not found');
  });

  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const base = 'http://127.0.0.1:' + server.address().port;

  try {
    // (a) Verify 30-chunk pipeTo byte-for-byte
    {
      let expected = '';
      for (let i = 0; i < 30; i++) {
        expected += '<chunk-' + i + '>' + 'x'.repeat(200 + (i % 17)) + '</chunk-' + i + '>\n';
      }
      const r = await fetch(base + '/pipe30');
      check('pipe30 status', r.status, 200);
      check('pipe30 ct', r.headers.get('content-type'), 'text/html; charset=utf-8');
      check('pipe30 hdr', r.headers.get('x-stream-mode'), 'pipe30');
      const body = await r.text();
      check('pipe30 body', body, expected);
    }

    // (b) Verify cork/uncork _writev
    {
      let expected = '';
      for (let i = 0; i < 16; i++) expected += (i % 2 === 0 ? 'B' : 'S') + i + ':';
      expected += 'END';
      const r1 = await fetch(base + '/cork-stream');
      check('cork-stream status', r1.status, 200);
      check('cork-stream hdr', r1.headers.get('x-cork'), '1');
      check('cork-stream body', await r1.text(), expected);

      const r2 = await fetch(base + '/cork-single');
      check('cork-single status', r2.status, 200);
      check('cork-single body', await r2.text(), 'alpha-beta-gamma');
    }

    // (c) Verify SSE immediate flush BEFORE res.end() (handleFetch streams
    // incrementally; loopback fetch verifies full Hyper op 50 + op 36 + op 39 path)
    {
      const hr = await server.handleFetch(new Request('http://127.0.0.1/sse'));
      check('sse handleFetch status', hr.status, 200);
      check('sse handleFetch ct', hr.headers.get('content-type'), 'text/event-stream');
      const reader = hr.body.getReader();
      const first = await reader.read();
      check('sse first chunk immediate', dec.decode(first.value), 'data: first-event\n\n');
      let rest = '';
      while (true) {
        const { value, done } = await reader.read();
        if (done) break;
        rest += dec.decode(value, { stream: true });
      }
      check('sse second chunk', rest, 'data: second-event\n\n');

      const r = await fetch(base + '/sse');
      check('sse loopback status', r.status, 200);
      check('sse loopback ct', r.headers.get('content-type'), 'text/event-stream');
      check('sse loopback body', await r.text(), 'data: first-event\n\ndata: second-event\n\n');
    }

    // (d) Verify > 256 KiB streaming backpressure & byte integrity
    {
      const r = await fetch(base + '/large');
      check('large status', r.status, 200);
      const bytes = new Uint8Array(await r.arrayBuffer());
      check('large len', bytes.byteLength, 40 * 8192);
      for (let i = 0; i < 40; i++) {
        const want = (i + 1) & 0xff;
        check('large start ' + i, bytes[i * 8192], want);
        check('large end ' + i, bytes[(i + 1) * 8192 - 1], want);
      }

      const r2 = await fetch(base + '/large64k');
      check('large64k status', r2.status, 200);
      const bytes2 = new Uint8Array(await r2.arrayBuffer());
      check('large64k len', bytes2.byteLength, 8 * 65536);
      for (let i = 0; i < 8; i++) {
        const want = (i + 10) & 0xff;
        check('large64k start ' + i, bytes2[i * 65536], want);
        check('large64k end ' + i, bytes2[(i + 1) * 65536 - 1], want);
      }
    }

    // (e) Verify mid-stream client AbortController cleanup
    {
      const ac = new AbortController();
      midStreamRes = null;
      midStreamClosed = null;
      const held = fetch(base + '/abort-mid', { signal: ac.signal }).catch(() => 'aborted');
      while (!midStreamRes) await new Promise((resolve) => setTimeout(resolve, 5));
      // Allow initial coalesced SSE frame to flush onto the stream before aborting.
      await new Promise((resolve) => setTimeout(resolve, 20));
      ac.abort();
      check('abort-mid fetch', await held, 'aborted');
      await midStreamClosed;
      check('abort-mid destroyed', midStreamRes.destroyed, true);
    }

    // (f) Verify concurrent streams do not corrupt each other's bytes
    {
      const [ra, rb] = await Promise.all([
        fetch(base + '/concurrent/A').then((r) => r.text()),
        fetch(base + '/concurrent/B').then((r) => r.text()),
      ]);
      let wantA = '', wantB = '';
      for (let i = 0; i < 20; i++) {
        wantA += '[A:' + i + ']';
        wantB += '[B:' + i + ']';
      }
      check('concurrent A', ra, wantA);
      check('concurrent B', rb, wantB);
    }

    console.log('ok');
  } catch (error) {
    console.log(String(error));
  }
  server.close();
}

if (http) main();
else console.log('ok');
