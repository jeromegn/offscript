'use strict';
if(typeof JAWSM!=='undefined')for(const name of ['AbortController', 'AbortSignal']) { const d=Object.getOwnPropertyDescriptor(globalThis,name);for(const part of ['get','set'])if(typeof d[part]==='function')assert(Function.prototype.toString.call(d[part])==='function '+d[part].name+'() { [native code] }','lazy native '+name); }
const engine=typeof JAWSM!=='undefined';
function assert(value,message){if(!value)throw new Error(message||'assertion failed');}
function error(fn){try{fn();return 'none';}catch(e){return e&&e.name||typeof e;}}
console.log(AbortController.name,AbortController.length,AbortSignal.name,AbortSignal.length);
console.log(Object.getPrototypeOf(AbortSignal)===EventTarget,Object.getPrototypeOf(AbortSignal.prototype)===EventTarget.prototype);
for(const [object,name] of [[AbortController.prototype,'abort'],[AbortSignal.prototype,'throwIfAborted'],[AbortSignal,'abort'],[AbortSignal,'any'],[AbortSignal,'timeout']]){const f=object[name];console.log(name,f.name,f.length);}
for(const [object,name] of [[AbortController.prototype,'signal'],[AbortSignal.prototype,'aborted'],[AbortSignal.prototype,'reason'],[AbortSignal.prototype,'onabort']]){const d=Object.getOwnPropertyDescriptor(object,name);console.log(name,d.get.name,d.get.length,d.configurable,error(()=>d.get.call({})));}
const controller=new AbortController(),signal=controller.signal;
console.log(signal===controller.signal,signal instanceof AbortSignal,signal instanceof EventTarget,signal.aborted,signal.reason,signal.onabort,Object.prototype.toString.call(signal));
console.log(error(()=>new AbortSignal()),error(()=>AbortController()),error(()=>AbortSignal()),error(()=>AbortSignal.prototype.throwIfAborted.call({})));
class C extends AbortController{}const sub=new C();console.log(sub instanceof C,sub.signal instanceof AbortSignal);
let order=[];function handler(event){order.push('handler:'+String(this===signal)+':'+event.type+':'+event.isTrusted);}
signal.addEventListener('abort',()=>order.push('before'));signal.onabort=handler;signal.addEventListener('abort',()=>order.push('after'));assert(signal.onabort===handler);
controller.abort('reason');controller.abort('ignored');console.log(signal.aborted,signal.reason,order.join(','));
try{signal.throwIfAborted();}catch(reason){console.log('thrown identity',reason===signal.reason);}
const normal=new AbortController();console.log(normal.signal.throwIfAborted());normal.abort();console.log(normal.signal.reason.name,normal.signal.reason.code,normal.signal.reason instanceof DOMException);
const staticDefault=AbortSignal.abort();console.log(staticDefault.aborted,staticDefault.reason.name,staticDefault.reason.code);let nullReason=AbortSignal.abort(null);console.log(nullReason.reason===null,error(()=>nullReason.throwIfAborted()));
const value={why:'object'},staticValue=AbortSignal.abort(value);console.log(staticValue.reason===value);try{staticValue.throwIfAborted();}catch(x){console.log(x===value);}
const remove=new AbortController();let calls=0;remove.signal.onabort=()=>calls++;remove.signal.onabort=null;remove.abort();console.log('clear handler',calls,remove.signal.onabort);
const target=new EventTarget(),listen=new AbortController();let hits=0;const fn=()=>hits++;target.addEventListener('x',fn,{signal:listen.signal});target.dispatchEvent(new Event('x'));listen.abort();target.dispatchEvent(new Event('x'));target.addEventListener('x',fn,{signal:listen.signal});target.dispatchEvent(new Event('x'));console.log('signal option',hits);
const onceTarget=new EventTarget(),onceAbort=new AbortController();onceTarget.addEventListener('x',fn,{once:true,signal:onceAbort.signal});onceTarget.dispatchEvent(new Event('x'));onceAbort.abort();onceTarget.dispatchEvent(new Event('x'));console.log('once cleanup',hits);
console.log(error(()=>target.addEventListener('x',fn,{signal:{aborted:false}})),error(()=>target.addEventListener('x',fn,{signal:null})));
const first=new AbortController(),second=new AbortController();const combined=AbortSignal.any([first.signal,second.signal,first.signal]);const chained=AbortSignal.any([combined,second.signal]);order=[];
first.signal.addEventListener('abort',()=>order.push('source:'+combined.aborted+':'+chained.aborted));combined.addEventListener('abort',()=>order.push('combined'));chained.addEventListener('abort',()=>order.push('chained'));first.abort(value);second.abort('later');console.log(combined.aborted,combined.reason===value,chained.reason===value,order.join(','));
const early=AbortSignal.any([AbortSignal.abort('a'),AbortSignal.abort('b')]);console.log('early',early.reason,AbortSignal.any([]).aborted,error(()=>AbortSignal.any([AbortSignal.abort(),{}])));
// Standard-only checks for Web IDL sequences, attributes and timeout conversion.
if(engine){
 const c=new AbortController();const s=AbortSignal.any((function*(){yield c.signal;yield c.signal;})());c.abort(42);assert(s.reason===42,'iterable any');
 let closed=0;const invalid={[Symbol.iterator](){return {next(){return {value:{},done:false};},return(){closed++;return {};}};}};assert(error(()=>AbortSignal.any(invalid))==='TypeError'&&closed===0,'Web IDL sequence does not close');
 const src=new AbortController(),seen=[];src.signal.onabort=()=>seen.push('attribute');const callback=src.signal.onabort;src.signal.addEventListener('abort',callback);src.signal.removeEventListener('abort',callback);src.abort();assert(seen.join(',')==='attribute','attribute listener identity');
 for(const k of ['reason','throwIfAborted'])assert(Object.getOwnPropertyDescriptor(AbortSignal.prototype,k).enumerable,'IDL enumerability');for(const k of ['abort','any','timeout'])assert(Object.getOwnPropertyDescriptor(AbortSignal,k).enumerable,'static IDL enumerability');
 void AbortSignal;const scheduled=[];JAWSM.setAbortTimeout((callback,ms)=>scheduled.push([callback,ms]));
 assert(error(()=>AbortSignal.timeout(-1))==='TypeError'&&error(()=>AbortSignal.timeout(Infinity))==='TypeError'&&error(()=>AbortSignal.timeout(NaN))==='TypeError','enforce range');
 AbortSignal.timeout(1.9);AbortSignal.timeout(-0.5);AbortSignal.timeout(4294967296);AbortSignal.timeout(Number.MAX_SAFE_INTEGER);
 assert(scheduled[0][1]===1&&scheduled[1][1]===0&&scheduled[2][1]===4294967296&&scheduled[3][1]===1000000000000,'unsigned timeout conversion and chunks');
 assert(error(()=>AbortSignal.timeout(1n))==='TypeError'&&error(()=>AbortSignal.timeout(Number.MAX_SAFE_INTEGER+1))==='TypeError','timeout bounds');
 scheduled.length=0;JAWSM.setAbortTimeout();
}
console.log('standard sequence, handler identity, attributes and timeout checks');
// Keep one source alive while thousands of unobserved dependents die.
let collected=0,removedCollected=false,sourceCollected=false,inheritedTimeout;const gcSource=new AbortController();let registry,weakSourceDependent;
if(engine){
 inheritedTimeout=AbortSignal.any([AbortSignal.timeout(1)]);inheritedTimeout.onabort=()=>{};
 registry=new FinalizationRegistry(value=>{if(value==='removed')removedCollected=true;else if(value==='source')sourceCollected=true;else collected++;});
 (function(){for(let i=0;i<10000;i++)registry.register(AbortSignal.any([gcSource.signal]),i);})();
 (function(){const dependent=AbortSignal.any([gcSource.signal]),callback=()=>{};dependent.addEventListener('abort',callback);dependent.removeEventListener('abort',callback);registry.register(dependent,'removed');})();
 const callback=()=>{};
 weakSourceDependent=(function(){const c=new AbortController();registry.register(c.signal,'source');return AbortSignal.any([c.signal]);})();
 weakSourceDependent.addEventListener('abort',callback);
 let kept=0;const keep=new AbortController();(function(){const dependent=AbortSignal.any([keep.signal]);dependent.onabort=()=>kept++;})();
 JAWSM.collectGarbage();void gcSource.signal.aborted;void weakSourceDependent.aborted;JAWSM.collectGarbage();void gcSource.signal.aborted;
 keep.abort();assert(kept===1,'observed dependent must be retained');
}
const timed=AbortSignal.timeout(1);let timedEvent=false;
timed.addEventListener('abort',event=>{timedEvent=event.isTrusted&&event.target===timed&&event.currentTarget===timed&&event.eventPhase===2;});
setTimeout(()=>{
 if(engine){assert(inheritedTimeout.aborted&&inheritedTimeout.reason.name==='TimeoutError','dead timeout source must still abort its dependent');assert(collected>=9998,'dead dependent signals: '+collected);assert(removedCollected&&sourceCollected,'removed observer and weak source collection');assert(!weakSourceDependent.aborted,'unreachable source stays non-aborted');}
 assert(!gcSource.signal.aborted,'source remains alive');gcSource.abort('finished');
 console.log('timeout',timed.aborted,timed.reason.name,timed.reason.code,timedEvent);
 console.log('weak dependent cleanup checked');
},20);
// Native functions use the engine's common formatter; Node implements these
// APIs in JavaScript, so its oracle records only the successful check marker.
if(typeof JAWSM!=='undefined') {
 const native=fn=>assert(Function.prototype.toString.call(fn)==='function '+fn.name+'() { [native code] }','native reflection '+fn.name);
 for(const C of [AbortController,AbortSignal]) {
  native(C);
  for(const target of [C,C.prototype])if(target)for(const key of Reflect.ownKeys(target)) {
   const d=Object.getOwnPropertyDescriptor(target,key);
   for(const part of ['value','get','set'])if(typeof d[part]==='function')native(d[part]);
  }
 }
}
console.log('native reflection checked');
