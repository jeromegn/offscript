'use strict';
if(typeof JAWSM!=='undefined')for(const name of ['DOMException', 'TextEncoder', 'TextDecoder']) { const d=Object.getOwnPropertyDescriptor(globalThis,name);for(const part of ['get','set'])if(typeof d[part]==='function')assert(Function.prototype.toString.call(d[part])==='function '+d[part].name+'() { [native code] }','lazy native '+name); }
function assert(value) { if (!value) throw new Error('assertion failed'); }
function descriptor(o, k) { const d=Object.getOwnPropertyDescriptor(o,k); return [d.writable,d.enumerable,d.configurable].join(','); }
console.log(DOMException.name, DOMException.length, Object.getPrototypeOf(DOMException.prototype) === Error.prototype);
const names=['Error','IndexSizeError','DOMStringSizeError','HierarchyRequestError','WrongDocumentError','InvalidCharacterError','NoDataAllowedError','NoModificationAllowedError','NotFoundError','NotSupportedError','InUseAttributeError','InvalidStateError','SyntaxError','InvalidModificationError','NamespaceError','InvalidAccessError','ValidationError','TypeMismatchError','SecurityError','NetworkError','AbortError','URLMismatchError','QuotaExceededError','TimeoutError','InvalidNodeTypeError','DataCloneError','Unknown'];
for(const name of names) { const e=new DOMException('message',name); console.log(e.name,e.message,e.code,e instanceof DOMException,e instanceof Error,Object.prototype.toString.call(e)); assert(e.stack.split('\n')[0]===name+': message'); }
const e=new DOMException(); console.log(JSON.stringify(e.message),e.name,e.code,String(e));
const constants=Object.keys(DOMException); console.log(constants.join(','));
for(let i=0;i<constants.length;i++) { const k=constants[i]; assert(DOMException[k]===i+1 && DOMException.prototype[k]===i+1); assert(descriptor(DOMException,k)==='false,true,false' && descriptor(DOMException.prototype,k)==='false,true,false'); }
console.log(descriptor(DOMException,'prototype'),descriptor(globalThis,'DOMException'));
for(const key of ['name','message','code']) { const d=Object.getOwnPropertyDescriptor(DOMException.prototype,key); console.log(key,d.get.name,d.get.length,d.enumerable,d.configurable,d.set===undefined); try {d.get.call({});}catch(x){console.log(x.name);} }
try{DOMException();}catch(x){console.log(x.name);}
try{new DOMException(Symbol());}catch(x){console.log(x.name);}
let order=[]; const a=new DOMException({toString(){order.push('message');return 'x';}}, {toString(){order.push('name');return 'Y';}});if(typeof JAWSM!=='undefined'){assert(order.join(',')==='message,name');assert(String(a)==='Y: x');} console.log('object name conversion checked');
class Sub extends DOMException {} const sub=new Sub('sub','AbortError');console.log(sub instanceof Sub,sub instanceof DOMException,sub.name,sub.code);
const proto={}; const custom=Reflect.construct(DOMException,['x','X'],function Other(){});console.log(custom.message,custom.name,custom instanceof DOMException);
console.log(Object.getOwnPropertyNames(e).filter(k=>k!=='stack').join(','));
const original=DOMException; globalThis.DOMException=123; console.log(DOMException); globalThis.DOMException=original; console.log(new DOMException('restored').message);
// Native functions use the engine's common formatter; Node implements these
// APIs in JavaScript, so its oracle records only the successful check marker.
if(typeof JAWSM!=='undefined') {
 const native=fn=>assert(Function.prototype.toString.call(fn)==='function '+fn.name+'() { [native code] }','native reflection '+fn.name);
 for(const C of [DOMException,TextEncoder,TextDecoder]) {
  native(C);
  for(const target of [C,C.prototype])if(target)for(const key of Reflect.ownKeys(target)) {
   const d=Object.getOwnPropertyDescriptor(target,key);
   for(const part of ['value','get','set'])if(typeof d[part]==='function')native(d[part]);
  }
 }
}
console.log('native reflection checked');
