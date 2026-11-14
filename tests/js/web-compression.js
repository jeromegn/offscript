// Original Compression Standard regression; stdout produced by Node 24.16.0.
function check(value, message) { if (!value) throw new Error(message); }
function raises(f) { try { f(); return 'none'; } catch(e) { return e.name; } }
async function collect(stream) {
  const reader = stream.getReader(), chunks = []; let size = 0;
  for (;;) { const r = await reader.read(); if (r.done) break; check(r.value instanceof Uint8Array, 'output type'); chunks[chunks.length] = r.value; size += r.value.byteLength; }
  const bytes = new Uint8Array(size); let at = 0;
  for (let i = 0; i < chunks.length; i++) { bytes.set(chunks[i], at); at += chunks[i].byteLength; }
  return bytes;
}
async function transform(C, format, chunks) {
  const source = new ReadableStream({start(c) { for(let i = 0; i < chunks.length; i++) c.enqueue(chunks[i]); c.close(); }});
  return collect(source.pipeThrough(new C(format)));
}
function same(a,b) { check(a.length === b.length, 'byte length'); for(let i=0;i<a.length;i++) check(a[i]===b[i], 'byte '+i); }
(async function () {
  // Register the outer catch before poisoning then; Promise.prototype.catch
  // itself must perform the specified observable lookup of then.
  await 0;
  const formats = ['deflate','deflate-raw','gzip','brotli'];
  if (typeof JAWSM === 'object') {
    const descriptor=Object.getOwnPropertyDescriptor(globalThis,'CompressionStream');
    check(descriptor.configurable && !descriptor.enumerable,'lazy global flags');
    check(Function.prototype.toString.call(descriptor.get).includes('[native code]'),'native lazy getter');
    check(Function.prototype.toString.call(descriptor.set).includes('[native code]'),'native lazy setter');
    const replacement=function(){};
    check(descriptor.set.call(globalThis,replacement)===undefined,'lazy setter result');
    const own=Object.getOwnPropertyDescriptor(globalThis,'CompressionStream');
    check(own.value===replacement && own.writable && own.configurable,'replace lazy global');
    Object.defineProperty(globalThis,'CompressionStream',descriptor);
  }
  const input = new TextEncoder().encode('Compression stream test: \u00e9 \u4e2d \ud83d\ude00\n'.repeat(5000));
  // Capture only constructor shells, then poison primordials before the first
  // instance initializes either the private Streams or compression algorithms.
  const C = CompressionStream, D = DecompressionStream;
  const oldThen=Promise.prototype.then, oldPush=Array.prototype.push, oldIterator=Array.prototype[Symbol.iterator];
  const oldCS=globalThis.CompressionStream, oldDS=globalThis.DecompressionStream, oldTS=globalThis.TransformStream;
  const poison=function(){throw new Error('modified primordial observed');};
  const engine = typeof JAWSM === 'object';
  if (engine) { Promise.prototype.then=poison;Array.prototype.push=poison;Array.prototype[Symbol.iterator]=poison; }
  globalThis.CompressionStream=poison;globalThis.DecompressionStream=poison;globalThis.TransformStream=poison;
  let total = 0;
  try {
    // Avoid resolving a user async function with another promise here: that
    // specified thenable lookup is observable, unlike internal reactions.
    const source = new ReadableStream({start(c){c.enqueue(input);c.close();}});
    const reader = source.pipeThrough(new C('gzip')).pipeThrough(new D('gzip')).getReader();
    for (;;) {
      const item = await reader.read(); if (item.done) break;
      for(let i=0;i<item.value.length;i++) check(item.value[i] === input[total+i], 'protected bytes');
      total += item.value.length;
    }
  } finally {
    Promise.prototype.then=oldThen;Array.prototype.push=oldPush;Array.prototype[Symbol.iterator]=oldIterator;
    globalThis.CompressionStream=oldCS;globalThis.DecompressionStream=oldDS;globalThis.TransformStream=oldTS;
  }
  check(total === input.length, 'protected length');console.log('primordials',true);
  for (const C of [CompressionStream, DecompressionStream]) {
    const p = C.prototype, r = Object.getOwnPropertyDescriptor(p, 'readable'), w = Object.getOwnPropertyDescriptor(p, 'writable');
    console.log('shape',C.name,C.length,Object.keys(p).join(','),r.enumerable,r.configurable,r.set===undefined,w.get.length,
      Object.prototype.toString.call(new C('gzip')),Object.getOwnPropertyDescriptor(globalThis,C.name).writable,Object.getOwnPropertyDescriptor(globalThis,C.name).configurable);
    console.log('errors',raises(()=>C('gzip')),raises(()=>new C()),raises(()=>new C(undefined)),raises(()=>new C('GZIP')),raises(()=>new C('br')),raises(()=>new C(Symbol())),raises(()=>r.get.call({})),raises(()=>w.get.call(new TransformStream())));
    let conversions = 0;
    const x = new C({toString(){conversions++;return 'gzip';}});
    console.log('conversion',conversions,x.readable===x.readable,x.writable===x.writable);
    class Sub extends C {}
    const s = new Sub('gzip'); console.log('subclass',s instanceof Sub,s instanceof C,Object.getPrototypeOf(s)===Sub.prototype);
    if (typeof JAWSM === 'object') {
      for (const fn of [C,r.get,w.get]) check(Function.prototype.toString.call(fn).includes('[native code]'),'native functions');
      const order=[];const F=function(){};F.prototype=null;
      const target=new Proxy(F,{get(t,k){if(k==='prototype')order[order.length]='prototype';return t[k];}});
      const format={toString(){order[order.length]='format';return 'gzip';}};
      const constructed=Reflect.construct(C,[format],target);
      check(order.join(',')==='format,prototype','Web IDL constructor order');
      check(Object.getPrototypeOf(constructed)===p,'Web IDL intrinsic prototype fallback');
      order.length=0;check(raises(()=>Reflect.construct(C,['bad'],target))==='TypeError','bad enum');
      check(order.length===0,'invalid enum read prototype');
      const revocable=Proxy.revocable(F,{get(t,k){if(k==='prototype'){revocable.revoke();return null;}return t[k];}});
      check(raises(()=>Reflect.construct(C,['gzip'],revocable.proxy))==='TypeError','revoked new target');
    }
  }
  for (const format of formats) {
    const chunks = [input.subarray(0,1),new Uint8Array(0),input.subarray(1,1000),input.subarray(1000)];
    const encoded = await transform(CompressionStream,format,chunks);
    same(await transform(DecompressionStream,format,[encoded]),input);
    const reverseSource=new ReadableStream({start(c){c.enqueue(encoded);c.close();}});
    const recompressed=await collect(reverseSource.pipeThrough(new DecompressionStream(format)).pipeThrough(new CompressionStream(format)));
    same(await transform(DecompressionStream,format,[recompressed]),input);
    const pieces = []; for(let i=0;i<encoded.length;i++) pieces[i]=encoded.subarray(i,i+1);
    same(await transform(DecompressionStream,format,pieces),input);
    const empty = await transform(CompressionStream,format,[]);
    check(empty.length>0,'empty trailer'); same(await transform(DecompressionStream,format,[empty]),new Uint8Array(0));
    const junk = new Uint8Array(encoded.length+1); junk.set(encoded);
    let trailing = '', truncated = '', invalid = '', double = '';
    try { await transform(DecompressionStream,format,[junk]); } catch(e) { trailing=e.name; }
    try { await transform(DecompressionStream,format,[encoded.subarray(0,encoded.length-1)]); } catch(e) { truncated=e.name; }
    try { await transform(DecompressionStream,format,[new Uint8Array([255,255,255,255])]); } catch(e) { invalid=e.name; }
    try { await transform(DecompressionStream,format,[encoded,encoded]); } catch(e) { double=e.name; }
    if (typeof JAWSM === 'object' && format === 'gzip') check(double === 'TypeError', 'single gzip member');
    console.log('roundtrip',format,encoded.length>0,trailing,truncated,invalid,format === 'gzip' ? 'single member' : double);
    // BufferSource views: byte offsets and byte extents, independent of kind.
    const storage = new Uint8Array([0,65,66,67,68,0]);
    const wide=new Float64Array([1,2,3,4,5,6,7,8]);
    for (const chunk of [storage.buffer,new DataView(storage.buffer,1,4),new Uint16Array(storage.buffer,2,2),new DataView(wide.buffer,8,16)]) {
      const zipped = await transform(CompressionStream,format,[chunk]);
      const expected = chunk instanceof ArrayBuffer ? new Uint8Array(chunk) : new Uint8Array(chunk.buffer,chunk.byteOffset,chunk.byteLength);
      same(await transform(DecompressionStream,format,[new DataView(zipped.buffer,zipped.byteOffset,zipped.byteLength)]),expected);
    }
    for (const C of [CompressionStream,DecompressionStream]) {
      const bad = [undefined,null,1,[],{},new SharedArrayBuffer(0),new Uint8Array(new SharedArrayBuffer(1))];
      let rejected = 0;
      for (const chunk of bad) { try { await transform(C,format,[chunk]); } catch(e) { check(e instanceof TypeError,'bad input TypeError'); rejected++; } }
      console.log('chunks',C.name,format,rejected);
    }
    const cs = new CompressionStream(format), writer = cs.writable.getWriter();
    let settled = false; const pending = writer.write(input).then(()=>{settled=true;});
    await Promise.resolve(); await Promise.resolve();
    if (typeof JAWSM === 'object') check(writer.desiredSize === 0, 'default transform writable strategy');
    console.log('pressure',format,settled,typeof writer.desiredSize);
    const draining = collect(cs.readable); await pending; await writer.close();
    same(await transform(DecompressionStream,format,[await draining]),input);
    const original = new ReadableStream({start(c){c.enqueue(input);c.close();}});
    same(await collect(original.pipeThrough(new CompressionStream(format)).pipeThrough(new DecompressionStream(format))),input);
  }
  // Optional gzip framing and FHCRC are checked across one-byte chunks.
  const body = await transform(CompressionStream,'gzip',[input]);
  const header = new Uint8Array([31,139,8,30,0,0,0,0,0,255,4,0,1,2,3,4,110,97,109,101,0,99,111,109,109,101,110,116,0]);
  let crc = 4294967295;
  for(let i=0;i<header.length;i++){crc ^= header[i];for(let bit=0;bit<8;bit++) crc=(crc>>>1)^((crc&1)?3988292384:0);}
  crc = (crc ^ 4294967295)>>>0;
  const framed=new Uint8Array(header.length+2+body.length-10);framed.set(header);framed[header.length]=crc&255;framed[header.length+1]=(crc>>>8)&255;framed.set(body.subarray(10),header.length+2);
  const framedPieces=[];for(let i=0;i<framed.length;i++)framedPieces[i]=framed.subarray(i,i+1);
  same(await transform(DecompressionStream,'gzip',framedPieces),input);
  framed[header.length]^=1;let checksum='';try{await transform(DecompressionStream,'gzip',[framed]);}catch(e){checksum=e.name;}
  console.log('gzip header CRC',checksum);
  // Chunk rejection is a transformation error, not a synchronous write throw.
  if (typeof JAWSM === 'object') {
    let badString=false;try{await transform(CompressionStream,'gzip',['bytes']);}catch(e){badString=e instanceof TypeError;}
    check(badString,'strings are not BufferSource');
  }
  // Processing a chunk precedes enqueues, whose read-result resolution may
  // synchronously run a user then getter. No borrowed input can remain unread.
  if (typeof JAWSM === 'object') {
    const mutable=new Uint8Array(1048576);let seed=305419896;
    for(let i=0;i<mutable.length;i++){seed^=seed<<13;seed^=seed>>>17;seed^=seed<<5;mutable[i]=seed&255;}
    const expected=mutable.slice(),cs=new CompressionStream('gzip'),writer=cs.writable.getWriter();
    let mutated=false;const reading=collect(cs.readable);let zipped;
    Object.defineProperty(Object.prototype,'then',{configurable:true,get(){
      if(!mutated && Object.prototype.hasOwnProperty.call(this,'done') && this.value instanceof Uint8Array){mutated=true;mutable.fill(0);}
      return undefined;
    }});
    try{await writer.write(mutable);await writer.close();zipped=await reading;}
    finally{delete Object.prototype.then;}
    check(mutated,'observable enqueue then lookup');same(await transform(DecompressionStream,'gzip',[zipped]),expected);
    // A checksum failure belongs to the decompress step, before any output
    // from that same input chunk, even if it expands to many output pieces.
    const good=await transform(CompressionStream,'gzip',[input]);const bad=good.slice();bad[bad.length-8]^=1;
    const ds=new DecompressionStream('gzip'),reader=ds.readable.getReader(),dw=ds.writable.getWriter();
    const first=reader.read().then(()=> 'data',e=>e.name);
    const writing=dw.write(bad).catch(e=>e.name);
    check(await first==='TypeError','invalid chunk emitted output');check(await writing==='TypeError','checksum write error');
    // Trailing input is checked after enqueues, a distinct standard step.
    const extra=new Uint8Array(good.length+1);extra.set(good);
    const trailingStream=new DecompressionStream('gzip'),tr=trailingStream.readable.getReader(),tw=trailingStream.writable.getWriter();
    const trailingFirst=tr.read();const trailingWrite=tw.write(extra).catch(e=>e.name);
    check((await trailingFirst).value.length>0,'trailing input lost specified output');
    let trailingError='';try{for(;;){if((await tr.read()).done)break;}}catch(e){trailingError=e.name;}
    check(trailingError==='TypeError','trailing error order');
    check(await trailingWrite==='TypeError','trailing write error');
  }
  console.log('chunk ordering',true);
  // Releasing either side cancels codec resources and preserves reason identity.
  const cancel = new CompressionStream('gzip'), reason={why:'cancel'};
  const cw=cancel.writable.getWriter(); const closed=cw.closed.catch(e=>e===reason);
  await cancel.readable.cancel(reason); console.log('cancel',await closed);
  const abort = new DecompressionStream('gzip'), aw=abort.writable.getWriter();
  const read=abort.readable.getReader().read().catch(e=>e===reason);
  await aw.abort(reason);console.log('abort',await read);
  console.log('compression complete');
})().catch(e=>{console.log('FAIL',e.name,e.message);throw e;});
