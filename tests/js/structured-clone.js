'use strict';
const engine=typeof JAWSM!=='undefined';
function assert(value,message){if(!value)throw new Error(message||'assertion failed');}
function error(fn){try{fn();return 'none';}catch(e){return e&&e.name||typeof e;}}
if(engine&&globalThis.__cloneForeignRealm){
 const other=globalThis.__cloneForeignRealm,localClone=structuredClone;
 const foreign=new other.DOMException('foreign','AbortError');const local=localClone(foreign);assert(local instanceof DOMException&&local.name==='AbortError'&&local.message==='foreign','foreign DOMException');
 const back=other.structuredClone(new DOMException('local','TimeoutError'));assert(back instanceof other.DOMException&&back.name==='TimeoutError'&&back.message==='local','DOMException back to foreign realm');
 const getter=Object.getOwnPropertyDescriptor(DOMException.prototype,'name').get;assert(getter.call(foreign)==='AbortError','cross realm brand getter');
 const copies=localClone([new other.Map([[foreign,foreign]]),new other.Set([foreign]),new other.Date(4),new other.Uint32Array([5]),new other.TypeError('foreign')]);
 assert(copies[0] instanceof Map&&copies[1] instanceof Set&&copies[2] instanceof Date&&copies[3] instanceof Uint32Array&&copies[4] instanceof TypeError,'local intrinsic prototypes');assert([...copies[0].keys()][0]===copies[0].values().next().value&&[...copies[1]][0] === [...copies[0].keys()][0],'foreign aliases');
}
console.log(structuredClone.name,structuredClone.length,Object.getOwnPropertyDescriptor(globalThis,'structuredClone').writable,Object.getOwnPropertyDescriptor(globalThis,'structuredClone').configurable);
for(const x of [undefined,null,true,false,0,-0,NaN,Infinity,-Infinity,123n,-123456789012345678901234567890n,'a\0é😀\ud800'])assert(Object.is(structuredClone(x),x),'primitive '+typeof x);
console.log('primitives',error(()=>structuredClone()),error(()=>structuredClone(Symbol('s'))));
const shared={n:1},source={first:shared,second:shared};source.self=source;shared.parent=source;const copy=structuredClone(source);console.log('graph',copy!==source,copy.first!==shared,copy.first===copy.second,copy.self===copy,copy.first.parent===copy);
const proto={inherited:8},object=Object.create(proto);Object.defineProperty(object,'hidden',{value:3});object.a=1;object[Symbol('ignored')]=()=>{};Object.defineProperty(object,'accessor',{enumerable:true,get(){return {x:2};}});const plain=structuredClone(object);console.log('object',Object.getPrototypeOf(plain)===Object.prototype,Object.keys(plain).join(','),plain.a,plain.accessor.x,Object.getOwnPropertyDescriptor(plain,'accessor').get===undefined);
class UserClass{constructor(){this.x=2;}}console.log('class',Object.getPrototypeOf(structuredClone(new UserClass()))===Object.prototype);
const special=JSON.parse('{"__proto__":{"polluted":true}}'),specialCopy=structuredClone(special);console.log('data property',Object.hasOwn(specialCopy,'__proto__'),Object.getPrototypeOf(specialCopy)===Object.prototype,{}.polluted);
const a=[1,,undefined,4];a.extra={v:5};a.self=a;Object.defineProperty(a,'nonenum',{value:9});const ac=structuredClone(a);console.log('array',ac.length,0 in ac,1 in ac,2 in ac,Object.keys(ac).join(','),ac.self===ac,ac.extra!==a.extra,ac.extra.v);
const big=Array.from({length:1000},(_,i)=>i+0.5),bc=structuredClone(big);bc[2]=99;console.log('bulk array',bc.length,bc[999],big[2],bc[2]);
let visits=[];const ordered={get a(){visits.push('a');return {get x(){visits.push('x');return 1;}};},get b(){visits.push('b');return 2;}};structuredClone(ordered);console.log('getter order',visits.join(','));
const deleted={get a(){delete this.b;this.c=3;return 1;},b:2};console.log('deleted',Object.keys(structuredClone(deleted)).join(','));
let nested;const reentrant={get x(){nested=structuredClone({v:3});return 2;}};console.log('reentrant',structuredClone(reentrant).x,nested.v);
const thrown={};try{structuredClone({get x(){throw thrown;}});}catch(e){console.log('getter exception',e===thrown);}
for(const value of [new Boolean(false),new Number(-0),new String('é😀'),Object(12345678901234567890n)]){value.extra=()=>{};const cloned=structuredClone(value);console.log('wrapper',Object.prototype.toString.call(cloned),cloned!==value,Object.is(cloned.valueOf(),value.valueOf()),Object.keys(cloned).join(','));}
for(const value of [new Date(123456789),new Date(NaN)]){value.extra=()=>{};const cloned=structuredClone(value);console.log('date',cloned instanceof Date,cloned!==value,Object.is(cloned.getTime(),value.getTime()));}
const regex=/a(?<n>b)/gim;regex.lastIndex=7;regex.extra=()=>{};const rc=structuredClone(regex);console.log('regexp',rc instanceof RegExp,rc!==regex,rc.source,rc.flags,rc.lastIndex,Object.keys(rc).length);
const map=new Map();const key={v:1};map.set(key,{key});map.set(map,key);const mc=structuredClone(map);const mk=[...mc.keys()][0];console.log('map',mc instanceof Map,mc.size,mk!==key,mc.get(mk).key===mk,mc.get(mc)===mk);
const set=new Set();set.add(set);set.add({v:2});const sc=structuredClone(set);console.log('set',sc instanceof Set,sc.size,sc.has(sc),[...sc][1].v);
let changing;const changingKey={get x(){changing.clear();return 3;}};changing=new Map([[changingKey,1],['last',2]]);const changed=structuredClone(changing);console.log('map snapshot',changed.size,[...changed.keys()][0].x,changed.get('last'));
let changingSet;const setValue={get x(){changingSet.clear();return 4;}};changingSet=new Set([setValue,'last']);const changedSet=structuredClone(changingSet);console.log('set snapshot',changedSet.size,[...changedSet][0].x,changedSet.has('last'));
const buffer=new ArrayBuffer(64);new Uint8Array(buffer).set([1,2,3,4]);const views=[buffer,new Uint8Array(buffer,1,8),new Int16Array(buffer,2,4),new DataView(buffer,3,9)];const vc=structuredClone(views);console.log('views',vc[0]!==buffer,vc[1].buffer===vc[0],vc[2].buffer===vc[0],vc[3].buffer===vc[0],vc[1].byteOffset,vc[3].byteLength,vc[1][0]);vc[1][0]=44;console.log('independent bytes',new Uint8Array(buffer)[1],new Uint8Array(vc[0])[1]);
for(const C of [Uint8Array,Uint8ClampedArray,Int8Array,Uint16Array,Int16Array,Uint32Array,Int32Array,Float16Array,Float32Array,Float64Array,BigInt64Array,BigUint64Array]){const input=new C(3);input[0]=C===BigInt64Array||C===BigUint64Array?123n:7.5;input.extra=()=>{};const output=structuredClone(input);console.log('typed',C.name,output instanceof C,output.length,Object.is(output[0],input[0]),output.buffer!==input.buffer);}
const largeBuffer=new ArrayBuffer(102400);const largeBytes=new Uint8Array(largeBuffer);largeBytes[0]=9;largeBytes[102399]=7;const largeCopy=structuredClone(largeBuffer);console.log('bulk buffer',largeCopy.byteLength,new Uint8Array(largeCopy)[0],new Uint8Array(largeCopy)[102399]);
const resizable=new ArrayBuffer(8,{maxByteLength:32});new Uint8Array(resizable)[1]=5;const resizedCopy=structuredClone(resizable);resizedCopy.resize(16);console.log('resizable',resizedCopy.resizable,resizedCopy.maxByteLength,resizedCopy.byteLength,resizable.byteLength,new Uint8Array(resizedCopy)[1]);
const moved=new ArrayBuffer(12);new Uint8Array(moved)[2]=8;const movedView=new Uint8Array(moved);const movedCopy=structuredClone({buffer:moved,view:movedView},{transfer:[moved]});console.log('transfer',moved.byteLength,movedView.byteLength,movedCopy.buffer.byteLength,movedCopy.view.buffer===movedCopy.buffer,movedCopy.view[2]);
const unused=new ArrayBuffer(3);console.log('unused transfer',structuredClone(2,{transfer:[unused]}),unused.byteLength);
let duplicateReads=0;const duplicate=new ArrayBuffer(1);console.log('duplicate',error(()=>structuredClone({get x(){duplicateReads++;return 1;}},{transfer:[duplicate,duplicate]})),duplicateReads,duplicate.byteLength);
const failBuffer=new ArrayBuffer(4);console.log('failed transfer',error(()=>structuredClone({fn(){}},{transfer:[failBuffer]})),failBuffer.byteLength);
const detached=new ArrayBuffer(1);structuredClone(detached,{transfer:[detached]});console.log('detached',error(()=>structuredClone(detached)),error(()=>structuredClone(detached,{transfer:[detached]})));
console.log('transfer validation',error(()=>structuredClone(1,{transfer:[new Uint8Array(1)]})),error(()=>structuredClone(1,{transfer:[{}]})),error(()=>structuredClone(1,{transfer:[Symbol()]})),error(()=>structuredClone(1,{transfer:null})));
const sab=new SharedArrayBuffer(8,{maxByteLength:32});new Uint8Array(sab)[1]=5;const sharedCopy=structuredClone([sab,new Uint8Array(sab)]);new Uint8Array(sharedCopy[0])[2]=8;sab.grow(16);console.log('shared',sharedCopy[0]!==sab,sharedCopy[1].buffer===sharedCopy[0],sharedCopy[0].byteLength,new Uint8Array(sab)[2],sharedCopy[1][1],error(()=>structuredClone(sab,{transfer:[sab]})));
for(const C of [Error,EvalError,RangeError,ReferenceError,SyntaxError,TypeError,URIError]){const e=new C('message',{cause:{why:4}});e.stack='saved stack';e.extra=()=>{};const c=structuredClone(e);console.log('error',C.name,c instanceof C,c.name,c.message,c.stack,c.cause.why,c.cause!==e.cause,Object.keys(c).length);}
const cyclicError=new Error('cycle');cyclicError.cause=cyclicError;cyclicError.stack='saved';const ce=structuredClone(cyclicError);console.log('error cycle',ce.cause===ce);
const aggregate=new AggregateError([1],'aggregate');aggregate.stack='saved';const ae=structuredClone(aggregate);console.log('aggregate',ae.name,ae.message,ae.errors);
const dom=new DOMException('message','AbortError');dom.extra=()=>{};const dc=structuredClone(dom);console.log('DOMException',dc instanceof DOMException,dc.name,dc.message,dc.code,Object.keys(dc).length);
for(const value of [()=>{},Symbol(),Object(Symbol()),new WeakMap(),new WeakSet(),new WeakRef({}),new Proxy({},{}),Promise.resolve(),new Intl.NumberFormat()]){let caught;try{structuredClone(value);}catch(e){caught=e;}assert(caught instanceof DOMException&&caught.name==='DataCloneError'&&caught.code===25,'reject '+Object.prototype.toString.call(value));}
if(typeof SuppressedError==='function'){const input=new SuppressedError(1,2,'suppressed');input.stack='saved';const output=structuredClone(input);assert(output.name==='Error'&&output.message==='suppressed'&&output.cause===undefined&&output.error===undefined&&output.suppressed===undefined,'SuppressedError fallback');}
console.log('uncloneable brands checked');
if(engine){
 for(const value of [new TextEncoder(),new TextDecoder(),new EventTarget(),new Event('x'),new CustomEvent('x'),new AbortController(),new AbortController().signal])assert(error(()=>structuredClone(value))==='DataCloneError','unlisted platform object');
 assert(error(()=>new structuredClone({}))==='TypeError','not constructible');
 const r=new ArrayBuffer(8,{maxByteLength:32}),tracking=new Uint8Array(r),fixed=new Uint8Array(r,2,2),dv=new DataView(r,2);const c=structuredClone([r,tracking,fixed,dv]);c[0].resize(16);assert(c[1].length===16&&c[2].length===2&&c[3].byteLength===14,'resizable view metadata');
 r.resize(1);assert(error(()=>structuredClone(fixed))==='DataCloneError'&&error(()=>structuredClone(dv))==='DataCloneError','out of bounds');
 const late=new ArrayBuffer(3);let read=0;late.transfer();assert(error(()=>structuredClone({get x(){read++;return 1;}},{transfer:[late]}))==='DataCloneError'&&read===1,'late transfer validation');
 const changingBuffer=new ArrayBuffer(4,{maxByteLength:16});const moved=structuredClone({buffer:changingBuffer,get x(){changingBuffer.resize(10);new Uint8Array(changingBuffer)[9]=31;return 1;}},{transfer:[changingBuffer]});assert(moved.buffer.byteLength===10&&new Uint8Array(moved.buffer)[9]===31,'transfer captures final storage');
 const seen=[];const e=new Error();Object.defineProperty(e,'name',{get(){seen.push('name');return 'TypeError';}});Object.defineProperty(e,'message',{value:{toString(){seen.push('message');return 'converted';}}});Object.defineProperty(e,'stack',{get(){seen.push('stack');return 'stack';}});const ec=structuredClone(e);assert(seen.join(',')==='name,message,stack'&&ec.message==='converted','Error observable order');
 const root={};let node=root;for(let i=0;i<10000;i++){node.next={i};node=node.next;}const deep=structuredClone(root);node=deep;let n=0;while(node.next){n++;node=node.next;}assert(n===10000,'iterative deep graph');
 if(typeof Temporal!=='undefined')assert(error(()=>structuredClone(Temporal.Now.instant()))==='DataCloneError','Temporal brand');
}
const descriptorOrder={get a(){Object.defineProperty(this,'b',{enumerable:false});Object.defineProperty(this,'c',{value:3,enumerable:true});return 1;},b:2};const descriptorCopy=structuredClone(descriptorOrder);assert(Object.keys(descriptorCopy).join(',')==='a,b'&&descriptorCopy.b===2,'enumerable names snapshot');
const accessorError=new Error();Object.defineProperty(accessorError,'message',{get(){throw 1;}});Object.defineProperty(accessorError,'cause',{get(){throw 2;}});accessorError.stack='saved';const accessorErrorCopy=structuredClone(accessorError);assert(!Object.hasOwn(accessorErrorCopy,'message')&&!Object.hasOwn(accessorErrorCopy,'cause'),'Error data descriptors');
const savedMap=Map,savedSet=Set,savedDate=Date;const intrinsicInputs=[new Map([[1,2]]),new Set([3]),new Date(4)];try{globalThis.Map=function(){throw 1;};globalThis.Set=function(){throw 2;};globalThis.Date=function(){throw 3;};const clones=structuredClone(intrinsicInputs);assert(clones[0] instanceof savedMap&&clones[1] instanceof savedSet&&clones[2] instanceof savedDate,'intrinsics independent of globals');}finally{globalThis.Map=savedMap;globalThis.Set=savedSet;globalThis.Date=savedDate;}
if(engine){const first=new ArrayBuffer(2),second=new ArrayBuffer(3);second.transfer();assert(error(()=>structuredClone(1,{transfer:[first,second]}))==='DataCloneError'&&first.detached,'ordered transfer commit');}
let proxyReads=0;const guardedProxy=new Proxy({}, {get(){proxyReads++;throw 1;},ownKeys(){proxyReads++;throw 2;}});assert(error(()=>structuredClone(guardedProxy))==='DataCloneError'&&proxyReads===0,'reject proxy without traps');
const revocable=Proxy.revocable({},{});revocable.revoke();assert(error(()=>structuredClone(revocable.proxy))==='DataCloneError','revoked proxy');
const conversionOrder=[],orderedTransfer=new ArrayBuffer(1);const transferOptions={get transfer(){conversionOrder.push('transfer');return {[Symbol.iterator](){conversionOrder.push('iterator');let n=0;return {next(){conversionOrder.push('next');return n++===0?{value:orderedTransfer,done:false}:{done:true};}};}};}};structuredClone({get x(){conversionOrder.push('value');assert(orderedTransfer.byteLength===1,'attached during graph walk');return 1;}},transferOptions);assert(conversionOrder.join(',')==='transfer,iterator,next,next,value'&&orderedTransfer.byteLength===0,'transfer conversion order');
console.log('standard construction, resizable views, transfer ordering and deep graph checks');
// Native functions use the engine's common formatter; Node implements these
// APIs in JavaScript, so its oracle records only the successful check marker.
if(typeof JAWSM!=='undefined') {
 const native=fn=>assert(Function.prototype.toString.call(fn)==='function '+fn.name+'() { [native code] }','native reflection '+fn.name);
 for(const C of [structuredClone]) {
  native(C);
  for(const target of [C,C.prototype])if(target)for(const key of Reflect.ownKeys(target)) {
   const d=Object.getOwnPropertyDescriptor(target,key);
   for(const part of ['value','get','set'])if(typeof d[part]==='function')native(d[part]);
  }
 }
}
console.log('native reflection checked');
