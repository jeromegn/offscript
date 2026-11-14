// Original fixture generation. The output is test data, not Node source.
const fs = require('node:fs');
const [format, kind, bytesArg, destination] = process.argv.slice(2), bytes = +bytesArg;
const pattern = new Uint8Array(Math.min(bytes, 8*1024*1024));
let x = 0x12345678;
const text = new TextEncoder().encode('A server processes request data, validates headers, and returns a response. JavaScript streams carry the bytes.\n');
for(let i=0;i<pattern.length;i++) {
  if(kind==='text') pattern[i]=text[i%text.length];
  else { x ^= x<<13; x ^= x>>>17; x ^= x<<5; pattern[i]=x&255; }
}
(async()=>{
  let position=0;
  const source=new ReadableStream({pull(c){if(position===bytes){c.close();return;}const start=position%pattern.length;const length=Math.min(65536,bytes-position,pattern.length-start);c.enqueue(pattern.subarray(start,start+length));position+=length;}});
  const chunks=[];let total=0;const reader=source.pipeThrough(new CompressionStream(format)).getReader();
  while(true){const r=await reader.read();if(r.done)break;chunks.push(r.value);total+=r.value.length;}
  const output=Buffer.concat(chunks);fs.writeFileSync(destination,output);fs.writeFileSync(destination+'.pattern',pattern);
})().catch(e=>{console.error(e);process.exitCode=1;});
