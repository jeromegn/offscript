// Original section/opcode encoder; memory.size's immediate selects memory 1.
function u(n){const a=[];do{const b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function sec(i,b){return [i].concat(u(b.length),b)}
const bytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(
 sec(1,[1,96,0,1,127]),sec(3,[1,0]),sec(5,[2,1,1,3,1,1,3]),
 sec(7,[3,1,97,2,0,1,98,2,1,1,102,0,0]),sec(10,[1,4,0,63,1,11])));
const e=new WebAssembly.Instance(new WebAssembly.Module(bytes)).exports;
const a=new Uint8Array(e.a.buffer),b=new Uint8Array(e.b.buffer);
a[0]=11;b[0]=22;
if(a[0]!==11||b[0]!==22||e.f()!==1)throw Error('multi-memory alias');
e.b.grow(1);
if(e.f()!==2||a.byteLength!==65536||b.byteLength!==0||new Uint8Array(e.b.buffer)[0]!==22)throw Error('multi-memory grow');
if(typeof e.a.toFixedLengthBuffer==='function'&&e.a.toFixedLengthBuffer()!==e.a.buffer)throw Error('fixed memory buffer identity');
console.log('multi-memory true');
