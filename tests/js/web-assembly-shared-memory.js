// Original binary encoder: imports a shared memory and exports atomic add,
// wait32, wait64, notify and grow. Each instruction is listed in its body.
function u(n){let a=[];do{let b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function str(s){return u(s.length).concat(Array.from(s,c=>c.charCodeAt(0)))}
function vec(a){return u(a.length).concat(...a)}
function sec(n,a){return [n].concat(u(a.length),a)}
function body(a){a=[0].concat(a,11);return u(a.length).concat(a)}
function type(p,r){return [96].concat(vec(p.map(x=>[x])),vec(r.map(x=>[x])))}
function exp(s,k,i){return str(s).concat(k,u(i))}
function check(v,m){if(!v)throw Error(m)}
function fails(C,f){let e;try{f()}catch(x){e=x}check(e instanceof C,'expected '+C.name)}
const bytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(
 sec(1,vec([type([127,127],[127]),type([127,127,126],[127]),type([127,126,126],[127]),type([127],[127])])),
 sec(2,vec([str('e').concat(str('m'),[2,3,1,4])])),sec(3,vec([[0],[1],[2],[0],[3]])),
 sec(7,vec([exp('add',0,0),exp('wait32',0,1),exp('wait64',0,2),exp('notify',0,3),exp('grow',0,4),exp('memory',2,0)])),
 sec(10,vec([body([32,0,32,1,254,30,2,0]),body([32,0,32,1,32,2,254,1,2,0]),body([32,0,32,1,32,2,254,2,3,0]),body([32,0,32,1,254,0,2,0]),body([32,0,64,0])]))));
const memory=new WebAssembly.Memory({initial:1,maximum:4,shared:true});
const module=new WebAssembly.Module(bytes),e=new WebAssembly.Instance(module,{e:{m:memory}}).exports;
check(e.memory===memory,'import/export identity');
fails(WebAssembly.LinkError,()=>new WebAssembly.Instance(module,{e:{m:new WebAssembly.Memory({initial:1,maximum:4})}}));
fails(WebAssembly.LinkError,()=>new WebAssembly.Instance(module,{e:{m:new WebAssembly.Memory({initial:1,maximum:5,shared:true})}}));
const narrower=new WebAssembly.Memory({initial:1,maximum:3,shared:true});
check(new WebAssembly.Instance(module,{e:{m:narrower}}).exports.memory===narrower,'logical maximum subtype');
const definedBytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(sec(5,[1,3,1,4]),sec(7,vec([exp('m',2,0)]))));
const defined=new WebAssembly.Instance(new WebAssembly.Module(definedBytes)).exports.m;
check(defined.buffer instanceof SharedArrayBuffer&&defined.grow(1)===1,'defined shared memory export');

// Import minimum matching uses the current size, while maximum matching keeps
// the declared logical maximum. The section encodes a memory-only import.
const requiresTwo=new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0].concat(sec(2,vec([str('e').concat(str('m'),[2,3,2,4])])))));
const grownImport=new WebAssembly.Memory({initial:1,maximum:4,shared:true});
fails(WebAssembly.LinkError,()=>new WebAssembly.Instance(requiresTwo,{e:{m:grownImport}}));
check(grownImport.grow(1)===1,'grow imported minimum');
new WebAssembly.Instance(requiresTwo,{e:{m:grownImport}});

const first=memory.buffer,view=new Int32Array(first),wide=new BigInt64Array(first);
check(first instanceof SharedArrayBuffer&&Object.isFrozen(first),'frozen SAB');
check(e.add(0,9)===0&&Atomics.add(view,0,1)===9&&e.add(0,0)===10,'atomic arithmetic aliases');
check(e.wait32(0,11,-1n)===1&&Atomics.wait(view,0,11)=== 'not-equal','expected comparison');
check(e.wait32(0,10,0n)===2&&Atomics.wait(view,0,10,0)==='timed-out','wait32 zero timeout');
wide[1]=7n;check(e.wait64(8,7n,0n)===2&&e.wait64(8,8n,-1n)===1,'wait64 comparison');
const result=Atomics.waitAsync(view,0,10);
check(result.async&&e.notify(0,1)===1,'native notify wakes JS waiter');
result.value.then(v=>{check(v==='ok','settled by native notify');console.log('shared waitAsync',v)});
const second=new WebAssembly.Memory({initial:1,maximum:4,shared:true});
const a=new Uint8Array(first,16,8),b=new Uint8Array(second.buffer,16,8),c=new Uint8Array(new SharedArrayBuffer(8));
a.set([1,2,3,4,5,6,7,8]);b.set(a);c.set(b);check(c.join(',')==='1,2,3,4,5,6,7,8','cross-backing copies');
const clone=structuredClone([first,new Int32Array(first)]);check(clone[0]!==first&&clone[1].buffer===clone[0]&&Atomics.load(clone[1],0)===10,'cloned SAB aliases and preserves graph');
const sliced=first.slice(16,24);check(new Uint8Array(sliced).join(',')===c.join(','),'SAB slice copies backing');
const copied=new Uint8Array(8);copied.set(a);check(copied.join(',')===c.join(','),'shared to ordinary bulk copy');
const dv=new DataView(first);dv.setFloat64(32,1.25,true);check(new Float64Array(first,32,1)[0]===1.25&&dv.getFloat64(32,true)===1.25,'DataView aliases');
check(memory.grow(0)===1&&first!==memory.buffer&&first.byteLength===65536,'zero grow replaces fixed buffer');
const before=memory.buffer;check(e.grow(1)===1&&before.byteLength===65536&&memory.buffer.byteLength===131072,'author growth replaces fixed buffer');
check(Atomics.load(new Int32Array(memory.buffer),0)===10&&new Uint8Array(memory.buffer)[131071]===0,'growth preserves and zeroes');
fails(RangeError,()=>memory.grow(3));check(e.grow(3)===-1,'author maximum refusal');
if(typeof memory.toResizableBuffer==='function'){
 const g=memory.toResizableBuffer(),tracking=new Uint8Array(g);check(g.growable&&g.maxByteLength===262144,'growable maximum');
 check(g===memory.buffer&&g===memory.toResizableBuffer(),'growable identity');g.grow(196608);
 check(g.byteLength===196608&&tracking.length===196608&&before.byteLength===65536,'live growable view');
 fails(RangeError,()=>g.grow(196609));fails(RangeError,()=>g.grow(65536));
 const fixed=memory.toFixedLengthBuffer();check(!fixed.growable&&fixed!==g&&fixed.byteLength===196608,'fixed conversion');
 check(memory.grow(1)===3&&g.byteLength===262144&&fixed.byteLength===196608,'old growable buffer remains live');
}
console.log('shared memory aliases and growth');
