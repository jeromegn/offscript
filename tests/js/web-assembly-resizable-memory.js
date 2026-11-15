// Original Wasm opcodes: import memory m; grow(delta) = memory.grow 0.
function check(v){if(!v)throw Error('resizable memory')}
function raises(C,f){let caught=false;try{f()}catch(e){caught=e instanceof C}check(caught)}
function sec(i,b){return [i,b.length].concat(b)}
if(typeof WebAssembly.Memory.prototype.toResizableBuffer==='function'){
 const memory=new WebAssembly.Memory({initial:1,maximum:4});
 const fixed=memory.buffer,old=new Uint8Array(fixed);old[0]=17;
 const buffer=memory.toResizableBuffer();
 check(fixed.detached&&buffer.resizable&&buffer.maxByteLength===262144&&memory.buffer===buffer);
 check(memory.toResizableBuffer()===buffer);
 const tracking=new Uint8Array(buffer),bounded=new Uint8Array(buffer,0,16),view=new DataView(buffer);
 check(tracking[0]===17);buffer.resize(131072);
 check(tracking.length===131072&&bounded.length===16&&view.byteLength===131072&&memory.buffer===buffer);
 tracking[70000]=23;check(memory.grow(1)===2&&buffer.byteLength===196608&&tracking[70000]===23);
 check(memory.grow(0)===3&&memory.buffer===buffer&&!buffer.detached);
 const bytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(
  sec(1,[1,96,1,127,1,127]),sec(2,[1,1,101,1,109,2,1,1,4]),sec(3,[1,0]),
  sec(7,[1,1,103,0,0]),sec(10,[1,6,0,32,0,64,0,11])));
 const g=new WebAssembly.Instance(new WebAssembly.Module(bytes),{e:{m:memory}}).exports.g;
 check(g(1)===3&&buffer.byteLength===262144&&tracking.length===262144&&memory.buffer===buffer);
 raises(RangeError,()=>buffer.resize(262145));raises(RangeError,()=>buffer.resize(196608));
 raises(RangeError,()=>buffer.resize(262143));raises(TypeError,()=>buffer.transfer());
 const copy=buffer.slice(69999,70002);check(new Uint8Array(copy)[1]===23);
 const replacement=memory.toFixedLengthBuffer();
 check(buffer.detached&&!replacement.resizable&&tracking.length===0&&new Uint8Array(replacement)[70000]===23);
 check(memory.toFixedLengthBuffer()===replacement&&memory.buffer===replacement);
 memory.grow(0);check(replacement.detached);
 const again=memory.toResizableBuffer();
 raises(TypeError,()=>again.resize({valueOf(){memory.toFixedLengthBuffer();return 262144}}));
 check(again.detached);
 const unbounded=new WebAssembly.Memory({initial:0});
 raises(TypeError,()=>unbounded.toResizableBuffer());
 for(const key of ['toResizableBuffer','toFixedLengthBuffer']){
  const f=WebAssembly.Memory.prototype[key];check(f.length===0&&f.name===key);
  raises(TypeError,()=>f.call({}));check(Function.prototype.toString.call(f).includes('[native code]'));
 }
}
console.log('resizable memory true');
