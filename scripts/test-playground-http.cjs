// Run with Node 22.13+ as a fast contract test for the guest HTTP adapter.
// scripts/test-playground.cjs exercises the compiled projects in the browser.
const assert = require('node:assert/strict');
const { dispatch } = require('../site/playground-http/index.js');

async function test() {
  const app = {
    async fetch(request) {
      assert.equal(this, app);
      assert.equal(request.url, 'http://127.0.0.1:8000/items?limit=2');
      assert.equal(request.method, 'POST');
      assert.equal(request.headers.get('x-id'), '42');
      const item = await request.json();
      await assert.rejects(request.text(), TypeError);
      return Response.json(item, { status: 201, headers: { location: '/items/42' } });
    },
  };
  const result = await dispatch(app, {
    method: 'post', url: '/items?limit=2#fragment', headers: { 'X-Id': '42' }, body: '{"id":42}',
  });
  assert.equal(result.status, 201);
  assert.equal(result.headers.location, '/items/42');
  assert.equal(result.headers['content-type'], 'application/json');
  assert.equal(result.body, '{"id":42}');

  const split = await dispatch(() => new Response(new ReadableStream({
    start(controller) {
      controller.enqueue(Uint8Array.of(0xf0, 0x9f));
      controller.enqueue(Uint8Array.of(0x8d, 0x95));
      controller.close();
    },
  }), { headers: [['set-cookie', 'a=1'], ['set-cookie', 'b=2']] }), {});
  assert.equal(split.body, '🍕');
  assert.equal(split.headers['set-cookie'], 'a=1\nb=2');

  let cancelled = false;
  const head = await dispatch(request => {
    assert.equal(request.body, null);
    return new Response(new ReadableStream({ cancel() { cancelled = true; } }));
  }, { method: 'HEAD', body: 'left over from POST' });
  assert.equal(head.body, '');
  assert.ok(cancelled);

  // The limit counts bytes, including multibyte UTF-8 sequences.
  const text = 'é'.repeat(32768);
  assert.equal((await dispatch(() => new Response(text), {})).body, text);
  await assert.rejects(dispatch(() => new Response(text + 'x'), {}), /64 KiB/);
  let reason;
  const stream = new ReadableStream({
    pull(controller) { controller.enqueue(new Uint8Array(17000)); },
    cancel(error) { reason = error; throw new Error('bad cancellation hook'); },
  });
  await assert.rejects(dispatch(() => new Response(stream), {}), /64 KiB/);
  assert.ok(reason instanceof RangeError);
  assert.equal(stream.locked, false);
  const huge = { 'x-large': 'x'.repeat(65536) };
  await assert.rejects(dispatch(() => new Response(null, { headers: huge }), {}), /64 KiB/);
  const invalid = new ReadableStream({ start(controller) { controller.enqueue('oops'); } });
  await assert.rejects(dispatch(() => new Response(invalid), {}), /Uint8Array/);

  await assert.rejects(dispatch(app, { url: 'file:///work/test' }), /HTTP/);
  await assert.rejects(dispatch({}, {}), /default function/);
  await assert.rejects(dispatch(() => ({}), {}), /must return a Response/);
  await assert.rejects(dispatch(() => Response.error(), {}), /must return a Response/);
  console.log('HTTP playground adapter passed.');
}

test().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
