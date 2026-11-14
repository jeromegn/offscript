'use strict';
async function collect(stream) { const r=stream.getReader(),out=[]; while(true){const x=await r.read();if(x.done)break;out.push(x.value);}return out; }
async function main() {
  const encoder=new TextEncoderStream();const decoder=new TextDecoderStream(' UTF8 ',{fatal:true,ignoreBOM:true});
  console.log('metadata',encoder.encoding,decoder.encoding,decoder.fatal,decoder.ignoreBOM,encoder.readable===encoder.readable,encoder.writable===encoder.writable);
  console.log('types',encoder.readable instanceof ReadableStream,encoder.writable instanceof WritableStream,TextEncoderStream.length,TextDecoderStream.length);
  const bytes=await collect(ReadableStream.from(['A\ud83d','','\ude00','x\ud800','a','\udfff','\ud800']).pipeThrough(encoder));
  console.log('encoded',bytes.map(x=>Array.from(x).join(',')).join('|'));
  const input=[new Uint8Array([0xef,0xbb]),new Uint8Array([0xbf,0x41,0xf0]),new Uint8Array([0x9f,0x98]),new Uint8Array([0x80])];
  console.log('decoded',(await collect(ReadableStream.from(input).pipeThrough(new TextDecoderStream()))).join(''));
  const bom=await collect(ReadableStream.from([new Uint8Array([0xef,0xbb,0xbf,65])]).pipeThrough(new TextDecoderStream('utf-8',{ignoreBOM:true})));
  console.log('bom',bom[0].charCodeAt(0),bom[0].slice(1));
  const transferredBuffer=new ArrayBuffer(2),transferredView=new Uint8Array(transferredBuffer);transferredBuffer.transfer();
  console.log('detached',(await collect(ReadableStream.from([transferredView,transferredBuffer]).pipeThrough(new TextDecoderStream()))).length);
  console.log('flush',(await collect(ReadableStream.from([new Uint8Array([0xf0,0x9f])]).pipeThrough(new TextDecoderStream()))).join(''));
  console.log('utf16',(await collect(ReadableStream.from([new Uint8Array([65]),new Uint8Array([0,0x3d,0xd8,0,0xde])]).pipeThrough(new TextDecoderStream('utf-16le')))).join(''));
  const fatal=new TextDecoderStream('utf-8',{fatal:true}),fr=fatal.readable.getReader(),fw=fatal.writable.getWriter();
  const write=fw.write(new Uint8Array([0xff]));
  console.log('fatal',await fr.read().catch(e=>e.name),await write.catch(e=>e.name),await fw.closed.catch(e=>e.name));
  const bad=new TextDecoderStream(),br=bad.readable.getReader(),bw=bad.writable.getWriter();
  const invalid=bw.write(undefined);console.log('invalid',await br.read().catch(e=>e.name),await invalid.catch(e=>e.name));await bw.closed.catch(()=>{});
  let reads=[];const options={get fatal(){reads.push('fatal');return true;},get ignoreBOM(){reads.push('ignoreBOM');return false;}};
  new TextDecoderStream('utf-8',options);
  if(typeof JAWSM==='object' && reads.length!==2)throw Error('options read more than once');
  console.log('options',reads.slice(0,2).join(','));
  if(typeof JAWSM==='object')for(const C of [TextEncoderStream,TextDecoderStream])for(const key of Reflect.ownKeys(C.prototype)){
    const d=Object.getOwnPropertyDescriptor(C.prototype,key);for(const f of [d.value,d.get,d.set])if(typeof f==='function'&&!f.toString().includes('[native code]'))throw Error('native');
  }
  console.log('text done');
}
main().catch(e=>{console.log('FAIL',e.name,e.message);throw e;});
