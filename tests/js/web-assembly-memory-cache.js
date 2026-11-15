// Original binary encoding: imported callback and memory; grow then call back.
function check(x){if(!x)throw Error('memory cache')}
function sec(i,b){return [i,b.length].concat(b)}
const memory=new WebAssembly.Memory({initial:1,maximum:5});
let previous=memory.buffer, seen=0;
function read(a,b){check(previous.detached);const fresh=memory.buffer;check(fresh!==previous&&fresh===memory.buffer);previous=fresh;seen++;return a+b}
const bytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(
 sec(1,[1,96,2,127,127,1,127]),
 sec(2,[2,1,101,1,102,0,0,1,101,1,109,2,1,1,5]),
 sec(3,[1,0]),sec(7,[1,1,102,0,1]),
 sec(10,[1,13,0,32,0,64,0,26,32,0,32,1,16,0,11])));
const f=new WebAssembly.Instance(new WebAssembly.Module(bytes),{e:{f:read,m:memory}}).exports.f;
check(f(1,7)===8&&seen===1&&memory.buffer.byteLength===131072);
check(f(0,9)===9&&seen===2&&memory.buffer.byteLength===131072);
if(typeof memory.toResizableBuffer==='function'){
 const r=memory.toResizableBuffer();check(previous.detached&&memory.buffer===r);
 memory.grow(1);check(memory.buffer===r&&r.byteLength===196608);
 r.resize(262144);check(memory.buffer===r&&r.byteLength===262144);
 const fixed=memory.toFixedLengthBuffer();check(r.detached&&memory.buffer===fixed);
 memory.grow(0);check(fixed.detached&&memory.buffer!==fixed);
}
console.log('memory cache invalidation true');
