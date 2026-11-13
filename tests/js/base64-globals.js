'use strict';
function assert(value,message) { if(!value) throw new Error(message||'assertion failed'); }
function error(fn) { try { fn(); return 'NO ERROR'; } catch(e) { return e.name+','+(e instanceof DOMException)+','+(typeof e.code==='number'?e.code:0); } }
console.log(atob.name,atob.length,btoa.name,btoa.length);
for(const name of ['atob','btoa']) { const d=Object.getOwnPropertyDescriptor(globalThis,name); console.log(name,d.writable,d.enumerable,d.configurable); }
const values=['','f','fo','foo','foob','fooba','foobar','\x00\x7f\x80\xff','\xff'.repeat(256)];
for(const value of values) { const encoded=btoa(value); console.log(encoded,atob(encoded)===value,atob(encoded.replace(/=+$/,''))===value); }
for(const value of ['Zg==','Zg',' Z\tg\r=\n=\f','Zh==','Zm8','Zm9=','YWJj','\t \n\f\r','AA==','/w=='])console.log(JSON.stringify(value),JSON.stringify(atob(value)));
for(const value of ['A','A=','AA=','AA===','A===','====','Zg=','Zg===','Zg==x','Zg==\u000b','Zg==\u00a0','Zm8==','YWJj=','-_==','éé','\ud800'])console.log('bad',JSON.stringify(value),error(()=>atob(value)));
for(const value of ['Ā','a😀','\ud800','éĀ'])console.log('wide',error(()=>btoa(value)));
console.log(btoa(undefined), btoa(null), btoa(123),btoa(true));
console.log(error(()=>atob()),error(()=>btoa()),error(()=>atob(Symbol())),error(()=>btoa(Symbol())));
let calls=[];console.log(btoa({toString(){calls.push('coerce');return 'é';}}),calls.join(','));
if(typeof JAWSM!=='undefined'){assert(error(()=>new btoa('x'))==='TypeError,false,0');assert(error(()=>new atob('eA=='))==='TypeError,false,0');} console.log('nonconstructor standard checks');
const all=Array.from({length:256},(_,i)=>String.fromCharCode(i)).join(''); assert(atob(btoa(all))===all);
const sliced=('x'+all+'y').slice(1,-1);assert(atob(btoa(sliced))===all);
const joined=all+all;assert(atob(btoa(joined))===joined);
// Public replacement does not change the intrinsic exception type.
const intrinsic=DOMException;globalThis.DOMException=function Replacement(){};
try{atob('!');}catch(e){console.log(e instanceof intrinsic,e.name,e.code);}
globalThis.DOMException=intrinsic;
function hash(source) { let n=0;for(let i=0;i<source.length;i++)n=(Math.imul(n,31)+source.charCodeAt(i))|0;return n; }
// Node 24 does not expose Uint8Array base64 methods. Check shared kernels
// here when present, with the existing engine regressions as the other oracle.
if(typeof Uint8Array.fromBase64==='function') {
 assert(new Uint8Array([0,127,255]).toBase64()==='AH//');
 assert(Uint8Array.fromBase64('AH//').join(',')==='0,127,255');
 assert(error(()=>Uint8Array.fromBase64('Zh==',{lastChunkHandling:'strict'}))==='SyntaxError,false,0');
}
if(typeof Uint8Array.fromBase64==='function') {
 const large='YWFh'.repeat(262144), largeBytes=Uint8Array.fromBase64(large);
 assert(largeBytes.length===786432 && largeBytes[0]===97 && largeBytes[786431]===97 && largeBytes.toBase64()===large,'large shared kernel');
 for(let capacity=0;capacity<=8;capacity++) {
  const bytes=new Uint8Array(capacity);const result=bytes.setFromBase64('YWFhYWFh');
  assert(result.written===Math.min(Math.floor(capacity/3)*3,6),'partial '+capacity+': '+result.written);
  for(let i=0;i<result.written;i++)assert(bytes[i]===97);
 }
 const bytes=new Uint8Array(4);assert(error(()=>bytes.setFromBase64('YWFh!!!'))==='SyntaxError,false,0');assert(bytes[2]===97 && bytes[3]===0);
 assert(error(()=>Uint8Array.fromBase64('YWFhZh==',{lastChunkHandling:'strict'}))==='SyntaxError,false,0');
}
console.log('typed array kernels checked');
console.log(btoa(all));
console.log(new TextEncoder().encode(atob('/w==')).join(','));
const alphabet=['A','B','=',' ','\v','-'];let digest=0,count=0;
function check(input,depth){let result;try{const v=atob(input);result='ok:'+v;}catch(e){result=e.name;}
 digest=(Math.imul(digest,31)+hash(input+'|'+result))|0;count++;
 if(depth)for(const c of alphabet)check(input+c,depth-1);
}
check('',4);console.log('forgiving matrix',count,digest);
// Native functions use the engine's common formatter; Node implements these
// APIs in JavaScript, so its oracle records only the successful check marker.
if(typeof JAWSM!=='undefined') {
 const native=fn=>assert(Function.prototype.toString.call(fn)==='function '+fn.name+'() { [native code] }','native reflection '+fn.name);
 for(const C of [atob,btoa]) {
  native(C);
  for(const target of [C,C.prototype])if(target)for(const key of Reflect.ownKeys(target)) {
   const d=Object.getOwnPropertyDescriptor(target,key);
   for(const part of ['value','get','set'])if(typeof d[part]==='function')native(d[part]);
  }
 }
}
console.log('native reflection checked');
