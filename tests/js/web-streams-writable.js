'use strict';
async function main() {
  const events = []; let c, finish;
  const stream = new WritableStream({start(x) { c = x; }, write(chunk, controller) { events.push('write '+chunk); if (controller !== c) throw Error('controller'); if (chunk === 1) return new Promise(r => finish = r); }, close() { events.push('close'); }});
  const writer = stream.getWriter();
  console.log('writer', stream.locked, writer.desiredSize, c.signal.aborted);
  const write1 = writer.write(1), write2 = writer.write(2);
  console.log('pressure', writer.desiredSize, writer.ready === writer.ready);
  await Promise.resolve(); console.log('inflight', events.join(','));
  finish(); await write1; await write2; await writer.ready;
  console.log('drained', writer.desiredSize, events.join(','));
  await writer.close(); await writer.closed; console.log('closed', writer.desiredSize, events.join(','));
  writer.releaseLock(); console.log('released', stream.locked);
  try { await writer.write(3); } catch (e) { console.log('released write',e.name); }
  let reason, signal;
  const aborted = new WritableStream({start(x) { signal = x.signal; signal.addEventListener('abort', () => events.push('abort event')); }, abort(x) { reason = x; events.push('abort sink'); }});
  const token = {}; await aborted.abort(token);
  console.log('abort', reason === token, signal.aborted, signal.reason === token, events.slice(-2).join(','));
  const error = new Error('write'); let ec;
  const errored = new WritableStream({start(x) { ec = x; }, write() { throw error; }}).getWriter();
  const p = errored.write('x'); console.log('error', await p.catch(e=>e===error), await errored.closed.catch(e=>e===error), errored.desiredSize);
  const q = new CountQueuingStrategy({highWaterMark: 3}), b = new ByteLengthQueuingStrategy({highWaterMark: NaN});
  console.log('strategy', q.highWaterMark, q.size('x'), q.size === new CountQueuingStrategy({highWaterMark: 0}).size, b.size(new Uint8Array(5)), Number.isNaN(b.highWaterMark));
  for (const C of [WritableStream,WritableStreamDefaultWriter,WritableStreamDefaultController,CountQueuingStrategy,ByteLengthQueuingStrategy]) {
    console.log(C.name,C.length);
    if (typeof JAWSM === 'object' && !C.toString().includes('[native code]')) throw Error('native');
  }
  console.log('writable done');
}
main().catch(e=>{console.log('FAIL',e.name,e.message);throw e;});
