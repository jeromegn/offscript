'use strict';

function assert(cond, msg) {
  if (!cond) throw new Error('Assertion failed: ' + msg);
}

function errName(fn) {
  try {
    fn();
    return 'none';
  } catch (e) {
    return (e && e.name) || typeof e;
  }
}

// 1. Synchronous status range RangeError & null-body status TypeError checks.
for (const badStatus of [0, 100, 101, 103, 199, 600, 999]) {
  assert(errName(() => new Response('ok', { status: badStatus })) === 'RangeError', 'status ' + badStatus);
  assert(errName(() => Response.json({ ok: true }, { status: badStatus })) === 'RangeError', 'json status ' + badStatus);
}
assert(errName(() => new Response(null, Response.error())) === 'RangeError', 'Response.error() init status 0');

for (const nullSt of [204, 205, 304]) {
  assert(errName(() => new Response('body', { status: nullSt })) === 'TypeError', 'non-null body on ' + nullSt);
  assert(errName(() => new Response('', { status: nullSt })) === 'TypeError', 'empty string body on ' + nullSt);
  assert(errName(() => new Response(new Uint8Array(0), { status: nullSt })) === 'TypeError', 'Uint8Array body on ' + nullSt);
  assert(errName(() => Response.json({ a: 1 }, { status: nullSt })) === 'TypeError', 'Response.json on ' + nullSt);
  const empty1 = new Response(null, { status: nullSt, headers: { 'X-Null': '1' } });
  const empty2 = new Response(undefined, { status: nullSt });
  assert(empty1.status === nullSt && empty1.body === null, 'null body status ' + nullSt);
  assert(empty1.headers.get('x-null') === '1', 'null body header ' + nullSt);
  assert(empty2.status === nullSt && empty2.body === null, 'undefined body status ' + nullSt);
}

// 2. Headers case-insensitivity, trimming, plain-object fast path & invalid token TypeError.
const h1 = new Response('hello', { headers: { 'Content-Type': 'text/html; charset=UTF-8' } });
assert(h1.headers.get('content-type') === 'text/html; charset=UTF-8', 'single plain header Content-Type');
assert(h1.headers.get('CONTENT-TYPE') === 'text/html; charset=UTF-8', 'case-insensitive get');
assert(h1.headers === h1.headers, 'Response.headers identity');

const hTrim = new Response('hi', { headers: { 'X-Custom-Token!#$%&': ' \t trimmed value \r\n ' } });
assert(hTrim.headers.get('x-custom-token!#$%&') === 'trimmed value', 'HTTP whitespace trim');
assert(hTrim.headers.get('content-type') === 'text/plain;charset=UTF-8', 'default text/plain preserved alongside custom header');

for (const badName of ['', 'bad name', 'x:y', 'x(y)', 'x\u0100', 'x\x7f']) {
  assert(errName(() => new Response('ok', { headers: { [badName]: '1' } })) === 'TypeError', 'bad header name ' + JSON.stringify(badName));
  assert(errName(() => new Headers({ [badName]: '1' })) === 'TypeError', 'Headers bad name ' + JSON.stringify(badName));
}
for (const badVal of ['a\0b', 'a\nb', 'a\rb', 'a\u0100b', '\u0100 ']) {
  assert(errName(() => new Response('ok', { headers: { 'x-test': badVal } })) === 'TypeError', 'bad header value');
  assert(errName(() => new Headers({ 'x-test': badVal })) === 'TypeError', 'Headers bad value');
}

// Evaluation order: invalid headers throw TypeError before invalid status throws RangeError.
assert(
  errName(() => new Response('ok', { headers: { 'bad name': '1' }, status: 999 })) === 'TypeError',
  'dictionary order headers before status'
);

console.log('sync-checks-ok');

(async function () {
  // 3. String, null, undefined, BOM, and lone-surrogate USVString Response bodies.
  const rStr = new Response('Hello, fast path!');
  assert(rStr.status === 200 && rStr.ok === true, 'default 200 ok');
  assert(rStr.bodyUsed === false, 'initial bodyUsed false');
  assert((await rStr.text()) === 'Hello, fast path!', 'string .text()');
  assert(rStr.bodyUsed === true, 'bodyUsed after .text()');
  let rereadErr = 'none';
  try { await rStr.text(); } catch (e) { rereadErr = e.name; }
  assert(rereadErr === 'TypeError', 'second .text() rejects TypeError');
  assert(rStr.body.locked === true, 'used string Response .body is locked');

  const rNull = new Response(null);
  assert(rNull.body === null && (await rNull.text()) === '' && rNull.bodyUsed === false, 'null Response .text()');
  const rUndef = new Response();
  assert(rUndef.body === null && (await rUndef.bytes()).byteLength === 0, 'undefined Response .bytes()');

  const rBom = new Response('\uFEFF{"bom":42}');
  assert((await rBom.json()).bom === 42, 'U+FEFF BOM stripped by .json()');
  const rSurrogate = new Response('pre-\uD800-post');
  assert((await rSurrogate.text()) === 'pre-\uFFFD-post', 'lone surrogate replaced with U+FFFD');

  // 4. Hono-style `new Response(base.body, base)` + `.headers.set(...)` without eager stream consumption.
  const base = new Response('<!doctype html><main>SSR</main>', {
    status: 201,
    headers: { 'Content-Type': 'text/html; charset=UTF-8' },
  });
  const baseStream = base.body;
  assert(baseStream instanceof ReadableStream, 'lazy .body is ReadableStream');
  assert(base.body === baseStream, '.body getter stable identity');
  const wrapped = new Response(baseStream, base);
  assert(wrapped.body === baseStream, 're-wrapped Response preserves stream identity');
  wrapped.headers.set('x-app', 'hono-preact-zod');
  assert(base.headers.get('x-app') === null, 're-wrapped headers do not mutate original Response');
  assert(wrapped.status === 201, 're-wrapped status preserved');
  assert(wrapped.headers.get('content-type') === 'text/html; charset=UTF-8', 're-wrapped content-type preserved');
  assert(wrapped.headers.get('x-app') === 'hono-preact-zod', 're-wrapped custom header set');
  assert((await wrapped.text()) === '<!doctype html><main>SSR</main>', 're-wrapped .text()');
  assert(wrapped.bodyUsed === true && base.bodyUsed === true && baseStream.locked === true, 're-wrapped consumption marks stream disturbed & locked');

  // 5. `.body.getReader()` default reader & BYOB reader on lazy string Response.
  const rRead = new Response('stream-chunks-ok');
  const reader = rRead.body.getReader();
  const chunks = [];
  while (true) {
    const step = await reader.read();
    if (step.done) break;
    assert(step.value instanceof Uint8Array, 'chunk is Uint8Array');
    chunks.push(new TextDecoder().decode(step.value));
  }
  assert(chunks.join('') === 'stream-chunks-ok', 'default reader bytes match');
  assert(rRead.bodyUsed === true, 'reader marks bodyUsed');

  const rByob = new Response('ABCDEF');
  const byob = rByob.body.getReader({ mode: 'byob' });
  const firstSlice = await byob.read(new Uint8Array(4));
  assert(!firstSlice.done && new TextDecoder().decode(firstSlice.value) === 'ABCD', 'BYOB first 4 bytes');
  const secondSlice = await byob.read(new Uint8Array(4));
  assert(!secondSlice.done && new TextDecoder().decode(secondSlice.value) === 'EF', 'BYOB remaining 2 bytes');
  const endSlice = await byob.read(new Uint8Array(4));
  assert(endSlice.done && endSlice.value.byteLength === 0, 'BYOB EOF 0-byte view');

  // 6. `.clone()` before and after `.body` materialization.
  const cBefore = Response.json({ k: 'v', n: 7 }, { headers: { 'x-clone': 'before' } });
  const cBeforeCopy = cBefore.clone();
  cBeforeCopy.headers.set('x-clone', 'mutated');
  assert(cBefore.headers.get('x-clone') === 'before', 'clone headers independent');
  assert((await cBefore.json()).n === 7 && (await cBeforeCopy.json()).k === 'v', 'clone before .body');

  const cAfter = new Response('teed-string');
  void cAfter.body;
  const cAfterCopy = cAfter.clone();
  assert((await cAfter.text()) === 'teed-string' && (await cAfterCopy.text()) === 'teed-string', 'clone after .body');

  // 7. Uint8Array and custom ReadableStream bodies.
  const u8Res = new Response(new Uint8Array([111, 107, 33]));
  assert((await u8Res.text()) === 'ok!', 'Uint8Array body .text()');

  const customStream = new ReadableStream({
    start(ctrl) {
      ctrl.enqueue(new TextEncoder().encode('part1-'));
      ctrl.enqueue(new TextEncoder().encode('part2'));
      ctrl.close();
    },
  });
  const rsRes = new Response(customStream, { headers: new Headers({ 'content-type': 'text/plain' }) });
  const ab = await rsRes.arrayBuffer();
  assert(new TextDecoder().decode(ab) === 'part1-part2', 'ReadableStream body .arrayBuffer()');

  console.log('async-checks-ok');
})().catch((e) => {
  console.log('ASYNC-FAIL:', e && (e.stack || e.message || e));
  throw e;
});
