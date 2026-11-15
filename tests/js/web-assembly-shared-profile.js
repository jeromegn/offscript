// Original section/opcode encoder. The module imports shared e.m and exports
// an i32.atomic.rmw.add of one at address zero (alignment exponent 2).
function sec(k,b){return [k,b.length].concat(b)}
const bytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(sec(1,[1,96,0,1,127]),sec(2,[1,1,101,1,109,2,3,1,2]),sec(3,[1,0]),sec(7,[1,1,102,0,0]),sec(10,[1,10,0,65,0,65,1,254,30,2,0,11])));
function check(x,m){if(!x)throw Error(m)}
function fails(C,fn){let error;try{fn()}catch(e){error=e}check(error instanceof C,'expected '+C.name)}
fails(TypeError,function(){new WebAssembly.Memory({initial:0,shared:true})});
fails(RangeError,function(){new WebAssembly.Memory({initial:2,maximum:1,shared:true})});
let order='';const descriptor={get initial(){order+='i';return 1},get maximum(){order+='m';return 2},get shared(){order+='s';return true}};
if(typeof JAWSM!=='undefined'){
 // This engine explicitly reserves no shared Wasm allocations yet. A valid
 // descriptor is an allocation RangeError, not a malformed-descriptor error.
 fails(RangeError,function(){new WebAssembly.Memory(descriptor)});
 for(let i=0;i<20;i++)fails(RangeError,function(){new WebAssembly.Memory({initial:0,maximum:0,shared:true})});
 check(!WebAssembly.validate(bytes),'unsupported author threads validate false');
 fails(WebAssembly.CompileError,function(){new WebAssembly.Module(bytes)});
}else{
 const memory=new WebAssembly.Memory(descriptor),old=memory.buffer;
 check(old instanceof SharedArrayBuffer&&old.byteLength===65536,'shared buffer');
 const view=new Int32Array(old);Atomics.store(view,0,9);
 check(WebAssembly.validate(bytes),'original atomic binary valid');
 const f=new WebAssembly.Instance(new WebAssembly.Module(bytes),{e:{m:memory}}).exports.f;
 check(f()===9&&Atomics.load(view,0)===10,'atomic interoperation');
 check(memory.grow(1)===1&&old.byteLength===65536&&memory.buffer!==old&&memory.buffer.byteLength===131072,'fixed shared wrapper growth');
 check(Atomics.load(new Int32Array(memory.buffer),0)===10,'shared growth aliases');
}
check(order==='ims','descriptor order');
console.log('Wasm shared profile explicit');
