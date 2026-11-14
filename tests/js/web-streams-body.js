'use strict';
// Original Node oracle adapter for the engine-private bridge. It uses Node's
// public stream primitives; it is test code, not an implementation shipped by
// an embedder or by the runtime.
function streams(operation, input, action) {
  if(operation==='create') {
    if(typeof input!=='function'||(action!==undefined&&typeof action!=='function'))throw TypeError('callback');
    let active=true;
    return new ReadableStream({type:'bytes',autoAllocateChunkSize:65536,
      async pull(c){const req=c.byobRequest,view=req.view,n=await input(view);if(!active)return;if(typeof n!=='number')throw TypeError('count');if(n<0||n!==Math.floor(n)||n>view.byteLength)throw RangeError('count');if(n===0){active=false;c.close();}req.respond(n);},
      cancel(reason){active=false;return action===undefined?undefined:action(reason);}
    },{highWaterMark:0});
  }
  if(operation!=='consume')throw TypeError('operation');
  return (async()=>{
    let r,bytes=true;
    try {r=input.getReader({mode:'byob'});}catch(_){bytes=false;r=input.getReader();}
    let view=bytes?new Uint8Array(65536):undefined,total=0;
    try {
      while(true){const item=await(bytes?r.read(view):r.read());if(item.done&&item.value===undefined)break;const chunk=item.value;if(!(chunk instanceof Uint8Array))throw TypeError('chunk');if(chunk.byteLength){total+=chunk.byteLength;if(action!==undefined)await action(chunk);}if(item.done)break;if(bytes)view=new Uint8Array(chunk.buffer);}
      return total;
    }catch(e){try{await r.cancel(e);}catch(_){}throw e;}finally{r.releaseLock();}
  })();
}
async function main(){
  const bridge=typeof JAWSM==='object'?JAWSM.streams:streams;
  console.log('hook',bridge.name,bridge.length);
  if(typeof JAWSM==='object'&&!bridge.toString().includes('[native code]'))throw Error('native hook');
  let pulls=0,first;
  const source=bridge('create',view=>{if(pulls++===3)return 0;view[0]=pulls;view[1]=9;return 2;});
  console.log('lazy',pulls,source instanceof ReadableStream);
  const chunks=[];
  const total=await bridge('consume',source,view=>{if(!first)first=view;chunks.push(Array.from(view).join(','));});
  console.log('body',total,chunks.join('|'),first.byteLength,source.locked);
  const original=new Uint8Array([5,6]),defaultStream=new ReadableStream({start(c){c.enqueue(original);c.close();}});
  const values=[];console.log('default',await bridge('consume',defaultStream,x=>values.push(x[0]+x[1])),values[0],original.byteLength,defaultStream.locked);
  const reason={};let cancelled;
  const failing=bridge('create',view=>{view[0]=1;return 1;},x=>{cancelled=x;});
  console.log('sink error',await bridge('consume',failing,()=>{throw reason;}).catch(e=>e===reason),cancelled===reason,failing.locked);
  let complete,seen;
  const pending=bridge('create',()=>new Promise(r=>complete=r),x=>{seen=x;});const reader=pending.getReader(),read=reader.read();
  for(let i=0;i<8;i++)await Promise.resolve();await reader.cancel(reason);complete(0);
  console.log('cancel',seen===reason,(await read).done);reader.releaseLock();
  const invalid=bridge('create',()=>-1),ir=invalid.getReader();console.log('invalid',await ir.read().catch(e=>e.name));await ir.closed.catch(()=>{});ir.releaseLock();
  const bad=new ReadableStream({start(c){c.enqueue('bad');c.close();}});console.log('type',await bridge('consume',bad).catch(e=>e.name),bad.locked);
  if(typeof JAWSM==='object') {
    const old=ReadableStream.prototype.getReader;ReadableStream.prototype.getReader=()=>{throw Error('public getReader');};
    try{if(await bridge('consume',bridge('create',()=>0))!==0)throw Error('private consume');}finally{ReadableStream.prototype.getReader=old;}
  }
  console.log('protected',true);
  console.log('body done');
}
main().catch(e=>{console.log('FAIL',e.name,e.message);throw e;});
