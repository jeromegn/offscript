'use strict';
if(typeof JAWSM!=='undefined')for(const name of ['EventTarget', 'Event', 'CustomEvent']) { const d=Object.getOwnPropertyDescriptor(globalThis,name);for(const part of ['get','set'])if(typeof d[part]==='function')assert(Function.prototype.toString.call(d[part])==='function '+d[part].name+'() { [native code] }','lazy native '+name); }
const engine=typeof JAWSM!=='undefined';
function assert(value,message){if(!value)throw new Error(message||'assertion failed');}
function error(fn){try{fn();return 'none';}catch(e){return e.name;}}
for(const C of [EventTarget,Event,CustomEvent]){
 console.log(C.name,C.length,Object.getOwnPropertyDescriptor(C,'prototype').writable,Object.prototype.toString.call(C.prototype));
}
console.log(Object.getPrototypeOf(CustomEvent)===Event,Object.getPrototypeOf(CustomEvent.prototype)===Event.prototype);
const e=new Event('hello',{bubbles:true,cancelable:true,composed:true});
console.log(e.type,e.bubbles,e.cancelable,e.composed,e.defaultPrevented,e.returnValue,e.cancelBubble,e.isTrusted,e.target,e.currentTarget,e.eventPhase,e.composedPath().length,typeof e.timeStamp,e.timeStamp>=0);
for(const name of ['NONE','CAPTURING_PHASE','AT_TARGET','BUBBLING_PHASE']){
 const d=Object.getOwnPropertyDescriptor(Event,name);if(engine)assert(Event.prototype[name]===Event[name],'prototype phase constants');console.log(name,Event[name],d.writable,d.enumerable,d.configurable);
}
for(const name of ['type','target','currentTarget','eventPhase','bubbles','cancelable','defaultPrevented','composed','timeStamp','returnValue','cancelBubble','srcElement']){
 const d=Object.getOwnPropertyDescriptor(Event.prototype,name);console.log(name,d.get.name,d.get.length,d.enumerable,d.configurable,error(()=>d.get.call({})));
}
for(const name of ['addEventListener','removeEventListener','dispatchEvent']){const f=EventTarget.prototype[name],d=Object.getOwnPropertyDescriptor(EventTarget.prototype,name);console.log(name,f.name,f.length,d.writable,d.enumerable,d.configurable);}
for(const name of ['preventDefault','stopPropagation','stopImmediatePropagation','composedPath','initEvent']){const f=Event.prototype[name];console.log(name,f.name,f.length);}
class T extends EventTarget{}class E extends Event{}class C extends CustomEvent{}
console.log(new T() instanceof EventTarget,new E('x') instanceof E,new C('x') instanceof Event);
console.log(error(()=>EventTarget()),error(()=>Event('x')),error(()=>CustomEvent('x')),error(()=>new Event()),error(()=>new Event(Symbol())),error(()=>new Event('x',1)));
const custom=new CustomEvent('custom',{detail:{x:1}});console.log(custom.type,custom.detail.x,custom.bubbles,custom.cancelable,custom.composed,Object.prototype.toString.call(custom));
const t=new EventTarget(),calls=[];
function first(ev){calls.push('first:'+String(this===t)+':'+ev.eventPhase+':'+String(ev.target===t)+':'+String(ev.currentTarget===t)+':'+String(ev.srcElement===t)+':'+ev.composedPath().length);}
function second(){calls.push('second');}
t.addEventListener('hello',first);t.addEventListener('hello',first,{once:true});t.addEventListener('hello',second);t.addEventListener('other',()=>calls.push('other'));
console.log('dispatch',t.dispatchEvent(e),calls.join('|'),e.target===t,e.currentTarget,e.eventPhase,e.composedPath().length);
t.removeEventListener('hello',first);calls.length=0;t.dispatchEvent(e);console.log(calls.join(','));
const obj={n:0,get handleEvent(){this.n++;return function(ev){calls.push('object:'+String(this===obj)+':'+ev.type);};}};t.addEventListener('obj',obj);if(engine)assert(obj.n===0,'deferred handleEvent');console.log('lazy handle checked');t.dispatchEvent(new Event('obj'));t.dispatchEvent(new Event('obj'));if(engine)assert(obj.n===2,'one handleEvent read per call');console.log(calls[calls.length-1]);
const mutation=new EventTarget(),order=[];
function removed(){order.push('removed');}
function added(){order.push('added');}
mutation.addEventListener('x',()=>{order.push('first');mutation.removeEventListener('x',removed);mutation.addEventListener('x',added);});mutation.addEventListener('x',removed);
mutation.dispatchEvent(new Event('x'));console.log('mutation1',order.join(','));order.length=0;mutation.dispatchEvent(new Event('x'));console.log('mutation2',order.join(','));
const once=new EventTarget();order.length=0;once.addEventListener('x',()=>{order.push('once');once.dispatchEvent(new Event('x'));},{once:true});once.addEventListener('x',()=>order.push('regular'));once.dispatchEvent(new Event('x'));console.log('nested once',order.join(','));
const cancel=new EventTarget();cancel.addEventListener('x',ev=>ev.preventDefault(),{passive:true});let passive=new Event('x',{cancelable:true});console.log('passive',cancel.dispatchEvent(passive),passive.defaultPrevented);
cancel.addEventListener('x',ev=>{ev.returnValue=false;ev.returnValue=true;});let active=new Event('x',{cancelable:true});console.log('cancel',cancel.dispatchEvent(active),active.defaultPrevented,active.returnValue);let immutable=new Event('x');console.log('uncancelable',cancel.dispatchEvent(immutable),immutable.defaultPrevented);
const stop=new EventTarget();order.length=0;stop.addEventListener('x',ev=>{order.push('a');ev.stopPropagation();ev.cancelBubble=false;order.push(String(ev.cancelBubble));});stop.addEventListener('x',()=>order.push('b'));stop.dispatchEvent(new Event('x'));console.log('stop',order.join(','));
const immediate=new EventTarget();order.length=0;immediate.addEventListener('x',ev=>{order.push('a');ev.stopImmediatePropagation();});immediate.addEventListener('x',()=>order.push('b'));immediate.dispatchEvent(new Event('x'));console.log('immediate',order.join(','));
const again=new EventTarget();let recursive;again.addEventListener('x',ev=>{recursive=error(()=>again.dispatchEvent(ev));ev.initEvent('ignored',true,true);});const running=new Event('x');again.dispatchEvent(running);if(engine)assert(recursive==='InvalidStateError','recursive brand');console.log('recursive checked',running.type);
active.initEvent('reset',true,false);if(engine)assert(active.target===null,'initEvent clears target');console.log('init',active.type,active.bubbles,active.cancelable,active.defaultPrevented,active.currentTarget,active.eventPhase);
// DOM behavior differs from Node's tree-free EventTarget implementation.
if(engine){
 const capture=new EventTarget(),order=[];capture.addEventListener('x',()=>order.push('bubble'));capture.addEventListener('x',()=>{order.push('capture');capture.addEventListener('x',()=>order.push('late bubble'));capture.addEventListener('x',()=>order.push('late capture'),true);},true);capture.dispatchEvent(new Event('x'));assert(order.join(',')==='capture,bubble,late bubble','capture order/snapshot');
 const event=new Event('x');event.stopPropagation();let n=0;capture.addEventListener('x',()=>n++);capture.dispatchEvent(event);assert(n===0 && !event.cancelBubble,'pre-stop and reset');
 const descriptor=Object.getOwnPropertyDescriptor(event,'isTrusted');assert(descriptor && descriptor.enumerable && !descriptor.configurable && !descriptor.set,'unforgeable');assert(error(()=>Object.defineProperty(event,'isTrusted',{value:true}))==='TypeError');
 const reads=[];const target=new EventTarget();target.addEventListener({toString(){reads.push('type');return 'x';}},null,{get capture(){reads.push('capture');return false;},get once(){reads.push('once');return false;},get passive(){reads.push('passive');return false;},get signal(){reads.push('signal');return undefined;}});assert(reads.join(',')==='type,capture,once,passive,signal','conversion order');
 const legacy=new CustomEvent('x',{composed:true,detail:1});legacy.initCustomEvent('y',true,true,2);assert(legacy.type==='y'&&legacy.detail===2&&legacy.composed,'initCustomEvent');
 const reports=[];JAWSM.webEventHooks({now(){return 1234;},reportException(error){reports.push(error.name);}});assert(new Event('clock').timeStamp===1234,'clock hook');
 const failures=new EventTarget();let after=0;failures.addEventListener('x',()=>{throw new Error('listener');});failures.addEventListener('x',()=>after++);assert(failures.dispatchEvent(new Event('x')) && after===1 && reports.join(',')==='Error','listener reporting');
 failures.addEventListener('x',{handleEvent:42});failures.dispatchEvent(new Event('x'));assert(after===2 && reports.join(',')==='Error,Error,TypeError','object reporting');JAWSM.webEventHooks();
}
console.log('standard capture, legacy, conversion, unforgeable and reporting checks');
// Native functions use the engine's common formatter; Node implements these
// APIs in JavaScript, so its oracle records only the successful check marker.
if(typeof JAWSM!=='undefined') {
 const native=fn=>assert(Function.prototype.toString.call(fn)==='function '+fn.name+'() { [native code] }','native reflection '+fn.name);
 native(Object.getOwnPropertyDescriptor(new Event('native'),'isTrusted').get);
 for(const C of [EventTarget,Event,CustomEvent]) {
  native(C);
  for(const target of [C,C.prototype])if(target)for(const key of Reflect.ownKeys(target)) {
   const d=Object.getOwnPropertyDescriptor(target,key);
   for(const part of ['value','get','set'])if(typeof d[part]==='function')native(d[part]);
  }
 }
}
console.log('native reflection checked');
