function check(a,b,label) { if(!Object.is(a,b)) throw new Error(label+': '+a+' != '+b); }
function boxed(view,value) { let n=view.length; if(!n) n=4; if(n>4) n=4; for(let i=0;i<n;i++) view[i]=value; }
function numeric(view,start) { let n=view.length; if(!n) n=4; if(n>4) n=4; for(let i=0;i<n;i++) view[i]=i*257.5+start*1; }
function invalid(view,value) { let n=view.length; if(!n) n=2; if(n>2) n=2; for(let i=0;i<n;i++) { view[-1]=value; view[1.5]=value; view[0/0]=value; view[1/0]=value; view[4294967296]=value; } }
let values=[0,-0,1,255,256,-1,-257,1.75,-1.75,4294967297,-4294967297,2**63,1e20,-1e20,1e300,-1e300,NaN,Infinity,-Infinity];
for(let size of [64,524288]) {
  let buffer=new ArrayBuffer(size), v=new Uint8Array(buffer,7,8);
  for(let value of values) { boxed(v,value); numeric(v,value); console.log(size,String(value),Array.from(v).join(',')); }
  let converted=0; invalid(v,{valueOf() { converted++; return 9; }}); check(converted,10,'invalid indices still convert values');
  check(v[-1],undefined,'negative');check(v[1.5],undefined,'fraction');check(v[NaN],undefined,'NaN');
  check(Object.getOwnPropertyNames(v).join(','),'0,1,2,3,4,5,6,7','no named numeric properties');
  for(let bad of [1n,Symbol('bad')]) { let threw=false; try { invalid(v,bad); } catch(e) { threw=e instanceof TypeError; } check(threw,true,'conversion before invalid index'); }
  let d=new Uint8Array(new ArrayBuffer(size),3,4), calls=0;
  boxed(d,{valueOf() { calls++; if(calls===1) d.buffer.transfer(); return 8; }});
  check(calls,4,'detachment conversion count'); check(d.length,0,'detached');
}
let r=new ArrayBuffer(8,{maxByteLength:16}), tracking=new Uint8Array(r), fixed=new Uint8Array(r,2,4);
boxed(tracking,3); r.resize(3); boxed(fixed,7); check(fixed.length,0,'out of bounds fixed');
numeric(tracking,-2.5); r.resize(8); console.log('resize',Array.from(tracking).join(','));
let conversions=0; boxed(tracking,{valueOf() { conversions++; if(conversions===1) r.resize(1); return 19; }}); check(conversions,4,'resize conversions'); check(tracking.length,1,'shrunken tracking');
class Sub extends Uint8Array {};
let sub=new Sub(4); Object.defineProperty(sub,'length',{value:0});
Object.defineProperty(Uint8Array.prototype,'0',{set() { throw new Error('numeric prototype setter'); },configurable:true});
boxed(sub,99); check(sub[0],99,'typed store ignores shadowed length and prototype setter'); delete Uint8Array.prototype[0];
for(let K of [Int8Array,Uint8ClampedArray,Uint16Array,Int32Array,Float16Array,Float32Array,Float64Array]) {
  let v=new K(4); numeric(v,255.5); console.log(K.name,Array.from(v).join(','));
}
let shared=new Uint8Array(new SharedArrayBuffer(8)); boxed(shared,17); check(shared[3],17,'shared fallback');
let array=[0,0,0,0]; boxed(array,NaN); check(Number.isNaN(array[0]),true,'ordinary array'); numeric(array,-3); check(array[3],769.5,'ordinary numeric array');
let sets=0, object={set 0(value) { sets+=value; }}; boxed(object,2); check(sets,2,'ordinary setter'); check(object[3],2,'ordinary property');
let proxy=new Proxy(new Uint8Array(4),{get(target,key) { return Reflect.get(target,key,target); },set(target,key,value) { sets++; target[key]=value; return true; }}); boxed(proxy,6); check(sets,6,'proxy set traps');
let dv=new DataView(new ArrayBuffer(4)); boxed(dv,1.5);check(dv[2],1.5,'DataView ordinary property');
for(let K of [BigInt64Array,BigUint64Array]) { let threw=false; try { boxed(new K(4),7); } catch(e) { threw=e instanceof TypeError; } check(threw,true,'BigInt kind fallback'); }
console.log('native stores ok');
