import stream, {
  Readable, Writable, Duplex, Transform, PassThrough, pipeline, finished, addAbortSignal,
  compose, isReadable, isErrored, isDisturbed, getDefaultHighWaterMark, duplexPair,
} from 'node:stream';
import S2 from 'stream';
import * as sp from 'node:stream/promises';
import * as web from 'node:stream/web';
import * as consumers from 'node:stream/consumers';
import zlib from 'node:zlib';
import { promisify } from 'node:util';
const p = (...a) => console.log(a.map(x => typeof x === 'string' ? x : JSON.stringify(x)).join(' '));
const errOf = (e) => e ? [e.name, e.code, e.message] : e;
const tick = () => new Promise((r) => setImmediate(r));

// Shape and identity.
p('identity', stream === S2, stream.Readable === Readable, stream.Stream === stream, stream.promises === sp.default,
  sp.pipeline === stream.promises.pipeline, sp.finished === stream.promises.finished,
  promisify(pipeline) === sp.pipeline, promisify(finished) === sp.finished);
p('classes', typeof Readable, typeof Writable, typeof Duplex, typeof Transform, typeof PassThrough,
  new PassThrough() instanceof Transform, new Transform() instanceof Duplex, new Duplex() instanceof Readable,
  new Duplex() instanceof Writable, new Readable() instanceof stream, new Writable() instanceof stream);
p('hwm', getDefaultHighWaterMark(false), getDefaultHighWaterMark(true), new Readable().readableHighWaterMark,
  new Writable({ objectMode: true }).writableHighWaterMark, new Duplex({ readableHighWaterMark: 7 }).readableHighWaterMark);
p('web', web.ReadableStream === globalThis.ReadableStream, web.WritableStream === globalThis.WritableStream,
  web.TransformStream === globalThis.TransformStream, typeof web.TextEncoderStream, typeof web.CountQueuingStrategy);

// Readable: paused mode, push/read, setEncoding, events.
{
  const log = [];
  const r = new Readable({ read() {} });
  r.on('readable', () => { let c; while ((c = r.read()) !== null) log.push('read:' + c); });
  r.on('end', () => log.push('end'));
  r.on('close', () => log.push('close'));
  r.push('ab'); r.push('cd'); r.push(null);
  await tick();
  p('readable', log, r.readableEnded, r.destroyed, r.readable);
}
{
  const r = new Readable({ read() {} });
  r.setEncoding('utf8');
  r.push(Buffer.from([0xe2, 0x82])); r.push(Buffer.from([0xac, 0x21])); r.push(null);
  const parts = [];
  for await (const chunk of r) parts.push(chunk);
  p('setEncoding', parts, r.readableEncoding);
}
{
  let n = 0;
  const r = new Readable({ highWaterMark: 4, read() { n++; this.push(n <= 3 ? 'x' + n : null); } });
  const parts = [];
  r.on('data', (c) => parts.push(c.toString()));
  await new Promise((res) => r.on('end', res));
  p('flowing', parts, n, r.readableFlowing);
}
{
  const r = new Readable({ objectMode: true, read() {} });
  r.push({ a: 1 }); r.push(2); r.push('three'); r.push(null);
  p('objectMode', r.readableObjectMode, r.readableLength, r.read(), r.read(), r.read(), r.read());
}
{
  const r = new Readable({ read() {} });
  r.push('hello'); r.unshift('>> ');
  p('unshift', r.read().toString(), r.readableLength);
  r.pause(); p('pause', r.isPaused(), r.readableFlowing); r.resume(); p('resume', r.isPaused(), r.readableFlowing);
}
{
  const r = new Readable({ read() {} });
  const err = await new Promise((res) => { r.on('error', res); r.destroy(new Error('kaboom')); });
  p('destroy', err.message, r.destroyed, errOf(r.errored), isErrored(r));
  const r2 = new Readable({ read() {} });
  r2.push('x'); r2.push(null); r2.push('late');
  p('push after EOF', await new Promise((res) => r2.on('error', (e) => res(errOf(e)))));
}

// Writable: backpressure, drain, cork/uncork/_writev, finish, errors.
{
  const log = [];
  const w = new Writable({
    highWaterMark: 5,
    write(chunk, enc, cb) { log.push('write:' + chunk); setImmediate(cb); },
  });
  const a = w.write('abc'); const b = w.write('defg');
  log.push('ret:' + a + ',' + b + ',' + w.writableLength + ',' + w.writableNeedDrain);
  w.on('drain', () => log.push('drain'));
  await new Promise((res) => w.once('drain', res));
  w.end('z', () => log.push('end cb'));
  await new Promise((res) => w.on('finish', () => { log.push('finish'); res(); }));
  await tick();
  p('backpressure', log, w.writableFinished, w.writableEnded, w.destroyed);
}
{
  const calls = [];
  const w = new Writable({
    write(chunk, enc, cb) { calls.push(['write', chunk.toString()]); cb(); },
    writev(chunks, cb) { calls.push(['writev', chunks.map((c) => c.chunk.toString())]); cb(); },
  });
  w.cork(); w.write('a'); w.write('b'); w.cork(); w.write('c');
  p('corked', w.writableCorked, w.writableLength);
  w.uncork(); p('uncork once', w.writableCorked); w.uncork();
  await tick();
  w.write('d');
  w.end();
  await new Promise((res) => w.on('finish', res));
  p('writev', calls);
}
{
  const w = new Writable({ decodeStrings: false, write(chunk, enc, cb) { this.got = [typeof chunk, enc]; cb(); } });
  w.write('é', 'utf8');
  p('decodeStrings', w.got);
  const w2 = new Writable({ write(chunk, enc, cb) { this.got = [Buffer.isBuffer(chunk), enc, chunk.toString('hex')]; cb(); } });
  w2.setDefaultEncoding('latin1'); w2.write('é');
  p('defaultEncoding', w2.got);
}
{
  const w = new Writable({ write(c, e, cb) { cb(new Error('write failed')); } });
  const events = [];
  w.on('error', (e) => events.push('error:' + e.message));
  w.on('close', () => events.push('close'));
  w.write('x', (e) => events.push('cb:' + (e && e.message)));
  await tick();
  p('write error', events, w.destroyed, errOf(w.errored));
  const ended = new Writable({ write(c, e, cb) { cb(); } });
  ended.end();
  const late = await new Promise((res) => { ended.on('error', (e) => res(errOf(e))); ended.write('late'); });
  p('write after end', late);
  try { new Writable().write(null); } catch (e) { p('null write', errOf(e)); }
  try { new Writable().write('x'); } catch (e) { p('unimplemented', errOf(e)); }
}
{
  const log = [];
  const w = new Writable({
    construct(cb) { log.push('construct'); setImmediate(cb); },
    write(c, e, cb) { log.push('write:' + c); cb(); },
    final(cb) { log.push('final'); cb(); },
    destroy(err, cb) { log.push('destroy:' + err); cb(err); },
  });
  w.write('1'); w.end('2');
  w.on('finish', () => log.push('finish'));
  await new Promise((res) => w.on('close', res));
  p('lifecycle', log);
}

// Duplex, Transform, PassThrough.
{
  const d = new Duplex({
    read() {},
    write(chunk, enc, cb) { this.push(String(chunk).toUpperCase()); cb(); },
    final(cb) { this.push(null); cb(); },
  });
  d.end('duplex');
  p('duplex', (await consumers.text(d)), d.allowHalfOpen);
  const [left, right] = duplexPair();
  left.write('ping');
  p('duplexPair', String(await new Promise((res) => right.once('data', res))));
}
{
  const t = new Transform({
    transform(chunk, enc, cb) { cb(null, String(chunk).split('').reverse().join('')); },
    flush(cb) { this.push('!'); cb(); },
  });
  t.write('abc'); t.end('de');
  p('transform', await consumers.text(t));
  const objs = new Transform({ objectMode: true, transform(o, e, cb) { this.push(o * 2); this.push(o * 3); cb(); } });
  objs.end(1);
  p('transform objects', await objs.toArray());
  const failing = new Transform({ transform(c, e, cb) { cb(new Error('bad chunk')); } });
  p('transform error', await new Promise((res) => { failing.on('error', (e) => res(e.message)); failing.write('x'); }));
  const pt = new PassThrough();
  pt.end(Buffer.from('pass'));
  p('passthrough', String(await consumers.buffer(pt)));
}

// pipe / unpipe.
{
  const src = new Readable({ read() {} });
  const got = [];
  const dest = new Writable({ write(c, e, cb) { got.push(String(c)); cb(); } });
  const events = [];
  dest.on('pipe', (s) => events.push('pipe:' + (s === src)));
  dest.on('unpipe', (s) => events.push('unpipe:' + (s === src)));
  p('pipe returns dest', src.pipe(dest) === dest);
  src.push('one'); await tick();
  src.unpipe(dest);
  src.push('two'); await tick();
  p('unpipe', got, events, src.readableFlowing);
  const dest2 = new PassThrough();
  src.pipe(dest2); src.push(null);
  p('pipe end', await consumers.text(dest2), dest.writableEnded);
}
{
  // pipe honours backpressure from a slow destination.
  let max = 0;
  const src = Readable.from(Array.from({ length: 20 }, (_, i) => Buffer.alloc(1024, i)), { objectMode: false });
  const dest = new Writable({
    highWaterMark: 2048,
    write(c, e, cb) { max = Math.max(max, this.writableLength); setImmediate(cb); },
  });
  src.pipe(dest);
  await new Promise((res) => dest.on('finish', res));
  p('pipe backpressure', max <= 2048, dest.writableFinished);
}

// Async iteration and Readable.from.
{
  const r = Readable.from(['a', 'b', 'c']);
  const parts = [];
  for await (const c of r) parts.push(c);
  p('from array', parts, r.readableObjectMode, r.destroyed);
  async function* gen() { yield 1; yield 2; yield 3; }
  p('from generator', await Readable.from(gen()).toArray());
  p('from string', await Readable.from('whole').toArray(), await Readable.from(Buffer.from('buf')).toArray().then((a) => a.map(String)));
  const early = Readable.from([1, 2, 3, 4]);
  for await (const v of early) { if (v === 2) break; }
  p('break destroys', early.destroyed);
  const failing = new Readable({ read() { this.destroy(new Error('iter fail')); } });
  try { for await (const _ of failing) {} } catch (e) { p('iter error', e.message); }
}

// Readable operators.
{
  const r = Readable.from([1, 2, 3, 4, 5, 6]);
  p('map/filter', await r.filter((x) => x % 2 === 0).map((x) => x * 10).toArray());
  p('take/drop', await Readable.from([1, 2, 3, 4, 5]).drop(1).take(3).toArray());
  p('reduce', await Readable.from([1, 2, 3]).reduce((a, b) => a + b, 0));
  p('some/every/find', await Readable.from([1, 2, 3]).some((x) => x > 2), await Readable.from([1, 2, 3]).every((x) => x > 2),
    await Readable.from([1, 2, 3]).find((x) => x > 1));
  const seen = []; await Readable.from(['x', 'y']).forEach((v) => seen.push(v));
  p('forEach/flatMap', seen, await Readable.from([1, 2]).flatMap((x) => [x, x]).toArray());
  p('asIndexedPairs', typeof Readable.prototype.asIndexedPairs);
}

// Web stream adapters.
{
  const rs = Readable.toWeb(Readable.from([Buffer.from('w1'), Buffer.from('w2')]));
  p('toWeb', rs instanceof ReadableStream, await new Response(rs).text());
  const back = Readable.fromWeb(new ReadableStream({ start(c) { c.enqueue(new TextEncoder().encode('from')); c.enqueue(new TextEncoder().encode('Web')); c.close(); } }));
  p('fromWeb', back instanceof Readable, await consumers.text(back));
  const objs = Readable.fromWeb(new ReadableStream({ start(c) { c.enqueue({ o: 1 }); c.close(); } }), { objectMode: true });
  p('fromWeb objects', await objs.toArray());
  const got = [];
  const ws = Writable.toWeb(new Writable({ write(c, e, cb) { got.push(String(c)); cb(); } }));
  const writer = ws.getWriter();
  await writer.write(new TextEncoder().encode('to')); await writer.write(new TextEncoder().encode('Web')); await writer.close();
  p('Writable.toWeb', ws instanceof WritableStream, got);
  const sink = [];
  const nodeW = Writable.fromWeb(new WritableStream({ write(chunk) { sink.push(new TextDecoder().decode(chunk)); } }));
  nodeW.write('a'); nodeW.end('b');
  await new Promise((res) => nodeW.on('finish', res));
  p('Writable.fromWeb', nodeW instanceof Writable, sink);
  const pair = Duplex.toWeb(new PassThrough());
  const w2 = pair.writable.getWriter(); w2.write(new TextEncoder().encode('dup')); w2.close();
  p('Duplex.toWeb', Object.keys(pair).sort(), await new Response(pair.readable).text());
  const ts = new TransformStream({ transform(chunk, c) { c.enqueue(new TextEncoder().encode(new TextDecoder().decode(chunk).toUpperCase())); } });
  const dup = Duplex.fromWeb(ts);
  dup.end('upper');
  p('Duplex.fromWeb', dup instanceof Duplex, await consumers.text(dup));
}

// pipeline and finished.
{
  const out = [];
  const err = await new Promise((res) => pipeline(
    Readable.from(['p1', 'p2']),
    new Transform({ transform(c, e, cb) { cb(null, String(c).toUpperCase()); } }),
    new Writable({ write(c, e, cb) { out.push(String(c)); cb(); } }),
    res,
  ));
  p('pipeline cb', err, out);
  const failure = await new Promise((res) => pipeline(
    Readable.from(['x']),
    new Transform({ transform(c, e, cb) { cb(new Error('mid')); } }),
    new PassThrough(),
    res,
  ));
  p('pipeline error', failure.message);
  try { pipeline(Readable.from(['x'])); } catch (e) { p('pipeline args', errOf(e)); }
}
{
  const out = [];
  await sp.pipeline(
    Readable.from(['g1', 'g2', 'g3']),
    async function* (source) { for await (const chunk of source) yield String(chunk) + ';'; },
    new Writable({ write(c, e, cb) { out.push(String(c)); cb(); } }),
  );
  p('promises.pipeline', out);
  const result = await sp.pipeline(Readable.from(['a', 'b']), async function (source) { let s = ''; for await (const c of source) s += c; return s; });
  p('pipeline return', result);
  const payload = Buffer.from('compress me '.repeat(1000));
  const chunks = [];
  await sp.pipeline(
    Readable.from([payload.subarray(0, 5000), payload.subarray(5000)]),
    zlib.createGzip(),
    zlib.createGunzip(),
    new Writable({ write(c, e, cb) { chunks.push(c); cb(); } }),
  );
  const joined = Buffer.concat(chunks);
  p('pipeline gzip', joined.equals(payload), joined.length);
  const gz = zlib.createGzip();
  const packed = await consumers.buffer(Readable.from([payload]).pipe(gz));
  p('pipe gzip', zlib.gunzipSync(packed).equals(payload), gz.bytesWritten, gz.destroyed);
  const brotli = await consumers.buffer(Readable.from([payload]).pipe(zlib.createBrotliCompress()).pipe(zlib.createBrotliDecompress()));
  p('pipe brotli', brotli.equals(payload));
  const bad = await sp.pipeline(Readable.from([Buffer.from('not gzip at all')]), zlib.createGunzip(), new PassThrough()).catch((e) => [e.code, e.errno]);
  p('pipeline gunzip error', bad);
}
{
  const r = Readable.from(['f']);
  r.resume();
  const err = await new Promise((res) => finished(r, res));
  p('finished', err, r.readableEnded);
  const w = new Writable({ write(c, e, cb) { cb(); } });
  const done = sp.finished(w);
  w.end('x');
  p('finished promise', await done, w.writableFinished);
  const broken = new PassThrough();
  const pending = new Promise((res) => finished(broken, res));
  broken.destroy();
  p('premature close', errOf(await pending));
  const cleanup = finished(new PassThrough(), () => {});
  p('finished cleanup', typeof cleanup);
}
{
  const controller = new AbortController();
  const r = addAbortSignal(controller.signal, new Readable({ read() {} }));
  const err = new Promise((res) => r.on('error', res));
  controller.abort();
  const e = await err;
  p('addAbortSignal', e.name, e.code, r.destroyed);
  const already = addAbortSignal(AbortSignal.abort(), new PassThrough());
  p('pre-aborted', await new Promise((res) => already.on('error', (e) => res(e.name))));
  try { addAbortSignal('nope', new PassThrough()); } catch (e) { p('bad signal', e.code); }
  const ac = new AbortController();
  const piped = sp.pipeline(new Readable({ read() {} }), new PassThrough(), { signal: ac.signal });
  ac.abort();
  p('pipeline abort', await piped.catch((e) => e.name));
}
{
  const c = compose(new Transform({ transform(ch, e, cb) { cb(null, String(ch) + '1'); } }),
    new Transform({ transform(ch, e, cb) { cb(null, String(ch) + '2'); } }));
  c.end('x');
  p('compose', await consumers.text(c));
  p('isReadable/isDisturbed', isReadable(new PassThrough()), isDisturbed(new PassThrough()));
}

// node:stream/consumers.
{
  const enc = new TextEncoder();
  p('text', await consumers.text(Readable.from(['he', 'llo'])));
  p('json', await consumers.json(Readable.from(['{"a":', '[1,2]}'])));
  const buf = await consumers.buffer(Readable.from([Buffer.from('ab'), Buffer.from('cd')]));
  p('buffer', Buffer.isBuffer(buf), buf.toString());
  const ab = await consumers.arrayBuffer(new ReadableStream({ start(c) { c.enqueue(enc.encode('web')); c.close(); } }));
  p('arrayBuffer', ab instanceof ArrayBuffer, ab.byteLength);
  const blob = await consumers.blob(Readable.from([enc.encode('blob!')]));
  p('blob', blob instanceof Blob, blob.size, await blob.text());
  async function* gen() { yield 'it'; yield enc.encode('er'); }
  p('iterable', await consumers.text(gen()));
  p('bad json', await consumers.json(Readable.from(['{'])).catch((e) => e.name));
}
p('done');
