'use strict';
async function main() {
  let controller;
  const ts = new TransformStream({start(c) {controller=c;},transform(x,c) {c.enqueue(x*2);},flush(c) {c.enqueue(99);}});
  console.log('transform',controller.desiredSize,ts.readable.locked,ts.writable.locked);
  const reader=ts.readable.getReader(),writer=ts.writable.getWriter();
  const write=writer.write(3);console.log('pressure',writer.desiredSize);
  console.log('read',(await reader.read()).value);await write;
  const close=writer.close();console.log('flush',(await reader.read()).value,(await reader.read()).done);await close;await writer.closed;
  const identity = new TransformStream();const chunk={x:1};const rr=identity.readable.getReader(),ww=identity.writable.getWriter();
  const pending=ww.write(chunk);console.log('identity',(await rr.read()).value===chunk);await pending;await ww.close();
  const out=[];await ReadableStream.from([1,2,3]).pipeThrough(new TransformStream({transform(x,c){c.enqueue(x+1);}})).pipeTo(new WritableStream({write(x){out.push(x);}}));
  console.log('pipeline',out.join(','));
  const error={};const bad=new TransformStream({transform(){throw error;}});const br=bad.readable.getReader(),bw=bad.writable.getWriter();
  const bp=bw.write(1);console.log('error',await br.read().catch(e=>e===error),await bp.catch(e=>e===error),await bw.closed.catch(e=>e===error));
  let cancelReason;
  const cancelled=new TransformStream({cancel(e){cancelReason=e;}});await cancelled.readable.cancel(error);
  console.log('cancel',cancelReason===error,await cancelled.writable.getWriter().closed.catch(e=>e===error));
  const ended=new TransformStream({start(c){c.enqueue('last');c.terminate();}});
  const er=ended.readable.getReader();console.log('terminate',(await er.read()).value,(await er.read()).done,await ended.writable.getWriter().closed.catch(e=>e.name));
  if (typeof JAWSM === 'object') {
    // The current standard checks the writable's state in the cancellation
    // reaction. Node 24 still implements the older synchronous behavior.
    let current;
    const latest = new TransformStream({start(c){current=c;}});
    const cancel = latest.readable.cancel('cancel'); current.error(error);
    if (await cancel.then(()=>false,e=>e===error) !== true) throw Error('current cancel ordering');
    await latest.writable.getWriter().closed.catch(()=>{});
  }
  console.log('current cancel ordering', true);
  console.log('transform done');
}
main().catch(e=>{console.log('FAIL',e.name,e.message);throw e;});
