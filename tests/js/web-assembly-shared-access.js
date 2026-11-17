// Every view caches its backing/width independently; cloning, subarray and
// species construction must not reuse the source backing's accessor selector.
function same(a,b,m){if(!Object.is(a,b))throw Error(m+': '+a+' != '+b)}
const first=new WebAssembly.Memory({initial:1,maximum:3,shared:true});
const second=new WebAssembly.Memory({initial:1,maximum:3,shared:true});
const buffers=[new ArrayBuffer(65536),new SharedArrayBuffer(65536),first.buffer,second.buffer];
for(const C of [Uint8Array,Int8Array,Uint8ClampedArray,Uint16Array,Int16Array,Uint32Array,Int32Array,Float32Array,Float64Array,BigInt64Array,BigUint64Array]){
 const big=C===BigInt64Array||C===BigUint64Array,value=big?17n:17;
 for(const buffer of buffers){
  const a=new C(buffer,64,8);a.fill(value);same(a[0],value,C.name+' read');
  const b=a.subarray(1,5);b[1]=value+value;same(a[2],value+value,'subarray aliases');
  const clone=structuredClone(a);same(clone[2],value+value,'cloned accessor');
  const slice=a.slice();same(slice[2],value+value,'ordinary slice');
  for(const target of buffers){const c=new C(target,128,8);c.set(a);same(c[2],value+value,'cross backing set');}
  if(C!==Uint8ClampedArray&&C!==Float32Array&&C!==Float64Array){
   same(Atomics.store(a,3,value),value,'atomic store');same(Atomics.load(a,3),value,'atomic load');
   same(Atomics.compareExchange(a,3,value,value+value),value,'atomic cmpxchg');same(a[3],value+value,'atomic replacement');
  }
 }
}
if(typeof first.toResizableBuffer==='function'){
 const buffer=first.toResizableBuffer(),a=new Uint16Array(buffer),b=new Float64Array(buffer);
 first.grow(1);same(a.length,65536,'tracking width');same(b.length,16384,'tracking float');
 a[65535]=123;same(new Uint16Array(first.buffer)[65535],123,'grown backing');
}
console.log('cached shared accessors');
