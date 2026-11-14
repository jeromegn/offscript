'use strict';
function check(value, message) { if (!value) throw new Error(message); }
function cloneError(fn) { try { fn(); } catch (e) { check(e.name === 'DataCloneError', 'clone error: ' + e.name); return; } throw new Error('clone accepted'); }
function delay() { return new Promise(resolve => setTimeout(resolve, 5)); }
async function main() {
  // A message transfer detaches aliases before the Encoding transform reads them.
  for (const C of [TextEncoderStream, TextDecoderStream]) {
    const channel = new MessageChannel();
    const buffer = new ArrayBuffer(4); new Uint8Array(buffer)[0] = 65;
    const received = new Promise(resolve => { channel.port2.onmessage = e => resolve(e.data); });
    channel.port1.postMessage(buffer, [buffer]);
    check(buffer.byteLength === 0, 'postMessage detachment');
    const moved = await received;
    const stream = new C(), writer = stream.writable.getWriter(), reader = stream.readable.getReader();
    if (C === TextDecoderStream) {
      const read = reader.read();
      await writer.write(new Uint8Array(moved, 0, 1));
      check((await read).value === 'A', 'decode moved data');
      const detached = new Uint8Array(new ArrayBuffer(1));
      channel.port1.postMessage(detached.buffer, [detached.buffer]);
      const emptyRead = reader.read();
      await writer.write(detached); await writer.close();
      check((await emptyRead).done, 'detached input is empty');
    } else {
      const read = reader.read(); await writer.write('A');
      check((await read).value[0] === 65, 'encode after message');
      await writer.close(); check((await reader.read()).done, 'encoder close');
    }
    channel.port1.close(); channel.port2.close();
  }
  console.log('encoding messages ok');
  for (const byTimeout of [false, true]) {
    const controller = new AbortController();
    const signal = byTimeout ? AbortSignal.timeout(5) : controller.signal;
    let canceled, aborted;
    const source = new ReadableStream({cancel(e) { canceled = e; }});
    const sink = new WritableStream({abort(e) { aborted = e; }});
    const pipe = source.pipeTo(sink, {signal});
    if (!byTimeout) setTimeout(() => controller.abort('timer abort'), 0);
    // Keep Node alive: its AbortSignal.timeout timer is unref'ed.
    const keepAlive = setTimeout(() => {}, 30);
    const reason = await pipe.then(() => { throw Error('pipe resolved'); }, e => e);
    clearTimeout(keepAlive);
    check(reason === signal.reason && canceled === reason && aborted === reason, 'abort identity');
    check(!source.locked && !sink.locked, 'pipe unlock');
    if (byTimeout) check(reason.name === 'TimeoutError', 'timeout reason');
  }
  console.log('abort timers piping ok');
  const channel = new MessageChannel();
  const values = [new URL('https://example.org/'), new URLSearchParams('a=1'), new URLPattern({pathname: '/x'}),
    new ReadableStream(), new WritableStream(), new TransformStream(),
    new TextEncoderStream(), new TextDecoderStream(), new MessageEvent('x')];
  const anotherChannel = new MessageChannel();
  anotherChannel.port1.close(); anotherChannel.port2.close(); values.push(anotherChannel);
  if (typeof ErrorEvent === 'function') {
    values.push(new ErrorEvent('x'), new PromiseRejectionEvent('x', {promise: Promise.resolve()}),
      new ByteLengthQueuingStrategy({highWaterMark: 1}), new CountQueuingStrategy({highWaterMark: 1}));
    let rc, bc, wc, tc;
    const readable = new ReadableStream({start(c) { rc = c; }});
    const bytes = new ReadableStream({type: 'bytes', start(c) { bc = c; }});
    const writable = new WritableStream({start(c) { wc = c; }});
    const transform = new TransformStream({start(c) { tc = c; }});
    const reader = readable.getReader(), byob = bytes.getReader({mode: 'byob'}), writer = writable.getWriter();
    const read = byob.read(new Uint8Array(1));
    values.push(rc, bc, wc, tc, reader, byob, writer, bc.byobRequest);
    bc.byobRequest.respond(1); await read;
    reader.releaseLock(); byob.releaseLock(); writer.releaseLock();
    await readable.cancel(); await bytes.cancel(); await writable.close();
    await transform.readable.cancel();
  }
  for (const value of values) {
    // Node currently treats Encoding wrappers as ordinary objects.
    if (typeof JAWSM !== 'undefined' || !(value instanceof TextEncoderStream || value instanceof TextDecoderStream)) {
      cloneError(() => structuredClone(value));
      cloneError(() => channel.port1.postMessage(value));
    }
    // Node supports stream transfer; this one-realm engine deliberately rejects it.
    if (typeof JAWSM !== 'undefined' || !(value instanceof ReadableStream || value instanceof WritableStream || value instanceof TransformStream)) {
      cloneError(() => structuredClone(value, {transfer: [value]}));
      cloneError(() => channel.port1.postMessage(value, [value]));
    }
  }
  // Failed serialization must precede transfer commit, for both entry points.
  for (const post of [false, true]) {
    const buffer = new ArrayBuffer(8);
    const input = {url: new URL('https://example.org/'), buffer};
    cloneError(() => post ? channel.port1.postMessage(input, [buffer]) : structuredClone(input, {transfer: [buffer]}));
    check(buffer.byteLength === 8, 'failed clone detached buffer');
  }
  const exception = new DOMException('m', 'AbortError');
  const copied = structuredClone(exception);
  check(copied.name === 'AbortError' && copied.message === 'm', 'exception serialization');
  const transferred = structuredClone({port: channel.port1}, {transfer: [channel.port1]});
  check(transferred.port instanceof MessagePort, 'port transfer');
  transferred.port.close(); channel.port2.close();
  console.log('clone brands ok');
  if (typeof ErrorEvent === 'function') {
    const errors = [], rejections = [];
    const errorHandler = e => { errors.push(e.error); e.preventDefault(); };
    const rejectionHandler = e => { rejections.push(e.reason); e.preventDefault(); e.promise.catch(() => {}); };
    addEventListener('error', errorHandler); addEventListener('unhandledrejection', rejectionHandler);
    const messages = new MessageChannel();
    messages.port2.onmessage = () => { throw 'message callback'; };
    messages.port1.postMessage(1);
    setTimeout(() => { throw 'timer callback'; }, 0);
    setTimeout(async () => { throw 'timer rejection'; }, 0);
    new ReadableStream({start(c) { c.enqueue(1); c.close(); }}).pipeTo(new WritableStream({write() { throw 'stream callback'; }}));
    for (let i = 0; i < 10 && (errors.length < 2 || rejections.length < 2); i++) await delay();
    check(errors.length === 2 && errors.includes('message callback') && errors.includes('timer callback'), 'global errors');
    check(rejections.length === 2 && rejections.includes('timer rejection') && rejections.includes('stream callback'), 'global rejections');
    messages.port1.close(); messages.port2.close();
    removeEventListener('error', errorHandler); removeEventListener('unhandledrejection', rejectionHandler);
  }
  console.log('callback reporting ok');
  for (const fn of [URL, URLSearchParams, ReadableStream, TextDecoderStream, MessageChannel, setTimeout])
    if (typeof JAWSM !== 'undefined') check(Function.prototype.toString.call(fn).includes('[native code]'), 'native reflection');
  console.log('web platform combined ok');
}
main().catch(e => { console.log('FAIL', e.name, e.message); throw e; });
