'use strict';
const log = console.log;
async function main() {
  for (const name of ['ReadableStream','ReadableStreamDefaultReader','ReadableStreamBYOBReader','ReadableStreamDefaultController','ReadableByteStreamController','ReadableStreamBYOBRequest']) {
    const C = globalThis[name];
    log(name, C.length, Object.prototype.toString.call(C.prototype));
    if (typeof JAWSM === 'object' && !C.toString().includes('[native code]')) throw Error('native constructor');
  }
  const heldPrototype = ReadableStream.prototype, heldReader = heldPrototype.getReader;
  let c, pulls = 0;
  const stream = new ReadableStream({start(x) { c = x; }, pull() { pulls++; }});
  const reader = stream.getReader();
  log('identity', heldPrototype === ReadableStream.prototype, heldReader === ReadableStream.prototype.getReader, reader instanceof ReadableStreamDefaultReader, c instanceof ReadableStreamDefaultController);
  log('locked', stream.locked, c.desiredSize);
  const pending = reader.read(); c.enqueue({x: 42}); log((await pending).value.x);
  c.enqueue('queued'); c.close(); const q = await reader.read(), end = await reader.read(); log(q.value, q.done, end.done);
  await reader.closed; reader.releaseLock(); log('released', stream.locked);
  try { await reader.read(); } catch (e) { log('released read', e.name); }
  const reason = {}; let observed;
  const cancelled = new ReadableStream({cancel(x) { observed = x; }});
  await cancelled.cancel(reason); log('cancel', observed === reason);
  const error = new Error('source'); const errored = new ReadableStream({start(x) { x.error(error); }}).getReader();
  log('error', await errored.read().catch(e => e === error), await errored.closed.catch(e => e === error));
  const sized = new ReadableStream({start(x) { c = x; }}, {highWaterMark: 4, size(x) { return x.length; }});
  c.enqueue('abc'); log('size', c.desiredSize); c.enqueue('de'); log('size', c.desiredSize);
  await sized.cancel(); log('size closed', c.desiredSize);
  const from = ReadableStream.from([1, Promise.resolve(2), 3]); let sum = 0;
  for await (const n of from) sum += n;
  log('iteration', sum, from.locked);
  let returned;
  const it = new ReadableStream({cancel(x) { returned = x; }}).values();
  const ret = await it.return(5); log('return', ret.value, ret.done, returned);
  const src = new ReadableStream({start(x) { x.enqueue({a: 1}); x.enqueue(2); x.close(); }});
  const [a,b] = src.tee(); const ar = a.getReader(), br = b.getReader();
  const av = (await ar.read()).value, bv = (await br.read()).value;
  log('tee alias', av === bv); log((await ar.read()).value, (await br.read()).value); log((await ar.read()).done, (await br.read()).done);
  const order = [];
  const ordered = new ReadableStream({start(x) { x.enqueue(1); x.close(); }}).getReader();
  ordered.closed.then(() => order.push('closed'));
  ordered.read().then(() => order.push('read'));
  await Promise.resolve(); await Promise.resolve(); log('order', order.join(','));
  class Derived extends ReadableStream {}
  const derived = new Derived({start(c){c.close();}});
  log('subclass',derived instanceof Derived,derived instanceof ReadableStream,(await derived.getReader().read()).done);
  const then = Promise.prototype.then, push = Array.prototype.push;
  let protectedStream;
  try {
    Promise.prototype.then = function(){throw Error('replaced then');};
    Array.prototype.push = function(){throw Error('replaced push');};
    protectedStream = ReadableStream.from([1,2]);
    const pr = protectedStream.getReader();
    const first = await pr.read(), second = await pr.read();
    if(first.value !== 1 || second.value !== 2) throw Error('primordials');
    await pr.read();
  } finally { Promise.prototype.then = then; Array.prototype.push = push; }
  log('protected',true);
  function callCallback(callback) { return callback(); }
  log('namespace', callCallback(()=>true));
  log('readable done');
}
main().catch(e => { console.log('FAIL', e.name, e.message); throw e; });
