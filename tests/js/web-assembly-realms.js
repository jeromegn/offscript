// The lib fixture and headless WPT host supply a real same-store realm.
// Node supplies the independent oracle through vm. The ordinary CLI exercises
// the same assertions against its current realm; it has no realm host hook.
let other;
if (typeof __wasmForeignRealm !== 'undefined') other = __wasmForeignRealm;
else if (typeof __wptCreateRealm === 'function') other = __wptCreateRealm();
else if (typeof require === 'function') other = require('node:vm').runInNewContext('globalThis');
function check(value, message) { if (!value) throw Error(message); }
const names = ['Module','Instance','Memory','Table','Global','CompileError','LinkError','RuntimeError','Tag','Exception'];
const bytes = new Uint8Array([0,97,115,109,1,0,0,0]);
if (other) {
  const foreign = other.WebAssembly;
  check(foreign !== WebAssembly, 'namespace identity');
  for (const name of names) {
    check(foreign[name] !== WebAssembly[name], name + ' constructor identity');
    check(foreign[name].prototype !== WebAssembly[name].prototype, name + ' prototype identity');
    const parent = Object.getPrototypeOf(foreign[name].prototype);
    check(parent === (name.endsWith('Error') ? other.Error.prototype : other.Object.prototype) || (name === 'Module' && Object.getPrototypeOf(parent) === other.Object.prototype), name + ' intrinsic parent');
    check(foreign[name].prototype.constructor === foreign[name], name + ' constructor backlink');
    const ctorParent = Object.getPrototypeOf(foreign[name]);
    check(ctorParent === (name.endsWith('Error') ? other.Error : other.Function.prototype) || (name === 'Module' && Object.getPrototypeOf(ctorParent) === other.Function.prototype), name + ' constructor parent');
  }
  check(Object.getPrototypeOf(foreign) === other.Object.prototype, 'namespace realm');
  const module = new foreign.Module(bytes);
  check(WebAssembly.Module.exports(module).length === 0, 'borrowed static accepts foreign module');
  if (typeof structuredClone === 'function') {
    const copy = structuredClone(module);
    check(copy instanceof WebAssembly.Module && copy !== module, 'module cloned into running realm');
  }
  const memory = new foreign.Memory({initial:1,maximum:2});
  check(WebAssembly.Memory.prototype.grow.call(memory, 1) === 1, 'borrowed memory method');
  // Buffer objects retain the realm of logical creation/reset, rather than
  // the realm of whichever getter happens to expose a lazy wrapper first.
  const localBufferGet=Object.getOwnPropertyDescriptor(WebAssembly.Memory.prototype,'buffer').get;
  const foreignBufferGet=Object.getOwnPropertyDescriptor(foreign.Memory.prototype,'buffer').get;
  const lazyMemory=new foreign.Memory({initial:0,maximum:3});
  const firstBuffer=localBufferGet.call(lazyMemory);
  check(Object.getPrototypeOf(firstBuffer)===other.ArrayBuffer.prototype,'buffer creation realm');
  const customBufferPrototype={};Object.setPrototypeOf(firstBuffer,customBufferPrototype);
  check(localBufferGet.call(lazyMemory)===firstBuffer&&Object.getPrototypeOf(firstBuffer)===customBufferPrototype,'cached buffer prototype mutation');
  WebAssembly.Memory.prototype.grow.call(lazyMemory,0);
  check(Object.getPrototypeOf(foreignBufferGet.call(lazyMemory))===ArrayBuffer.prototype,'buffer reset realm after grow zero');
  const unexposedMemory=new foreign.Memory({initial:0,maximum:3});
  WebAssembly.Memory.prototype.grow.call(unexposedMemory,1);
  check(Object.getPrototypeOf(foreignBufferGet.call(unexposedMemory))===ArrayBuffer.prototype,'unexposed buffer reset realm');
  // Original binary: imported memory e.m, g(i32,i32)->i32 with memory.grow.
  const growBytes=new Uint8Array([0,97,115,109,1,0,0,0,1,7,1,96,2,127,127,1,127,2,9,1,1,101,1,109,2,1,0,3,3,2,1,0,7,5,1,1,103,0,0,10,8,1,6,0,32,0,64,0,11]);
  const grownInWasm=new foreign.Memory({initial:0,maximum:3});
  const growExport=new WebAssembly.Instance(new WebAssembly.Module(growBytes),{e:{m:grownInWasm}}).exports.g;
  check(growExport(0,0)===0,'Wasm grow zero');
  check(Object.getPrototypeOf(foreignBufferGet.call(grownInWasm))===ArrayBuffer.prototype,'Wasm resets unexposed buffer realm');
  if(typeof WebAssembly.Memory.prototype.toResizableBuffer==='function'&&typeof foreign.Memory.prototype.toResizableBuffer==='function') {
    const rab=WebAssembly.Memory.prototype.toResizableBuffer.call(lazyMemory);
    check(Object.getPrototypeOf(rab)===ArrayBuffer.prototype,'resizable conversion realm');
    const fixed=foreign.Memory.prototype.toFixedLengthBuffer.call(lazyMemory);
    check(Object.getPrototypeOf(fixed)===other.ArrayBuffer.prototype,'fixed conversion realm');
  }
  const global = new foreign.Global({value:'i32',mutable:true}, 7);
  check(WebAssembly.Global.prototype.valueOf.call(global) === 7, 'borrowed global method');
  for (const name of ['CompileError','LinkError','RuntimeError']) {
    const e = new foreign[name]('foreign');
    check(e instanceof other.Error && !(e instanceof Error), name + ' Error realm');
  }
  // A primitive prototype asks GetFunctionRealm(newTarget) for the intrinsic.
  // A fresh target realm has never touched the native WebAssembly facade.
  let fresh;
  if (typeof __wptCreateRealm === 'function') fresh = __wptCreateRealm();
  else if (typeof require === 'function') fresh = require('node:vm').runInNewContext('globalThis');
  if (fresh) {
    const target = fresh.Function(''); target.prototype = 1;
    for (const [name,args] of [['Module',[bytes]],['Instance',[new WebAssembly.Module(bytes)]],['Memory',[{initial:0}]],['Table',[{element:'anyfunc',initial:0}]],['Global',[{value:'i32'}]],['Tag',[{parameters:[]}]],['Exception',[new WebAssembly.Tag({parameters:[]}),[]]],['CompileError',[]],['LinkError',[]],['RuntimeError',[]]]) {
      const result = Reflect.construct(WebAssembly[name],args,target);
      // Node 24 still uses the older Web IDL Object-prototype fallback.
      check(Object.getPrototypeOf(result) === fresh.WebAssembly[name].prototype || (typeof require === 'function' && !name.endsWith('Error') && (Object.getPrototypeOf(result) === fresh.Object.prototype || ((name === 'Tag' || name === 'Exception') && Object.getPrototypeOf(result) === WebAssembly[name].prototype))), name + ' fallback target realm');
    }
  }
  if (typeof JAWSM !== 'undefined') JAWSM.collectGarbage();
  let cloneRealm;
  if (typeof __wptCreateRealm === 'function') cloneRealm = __wptCreateRealm();
  else if (typeof require === 'function') cloneRealm = require('node:vm').runInNewContext('globalThis');
  if (cloneRealm && typeof cloneRealm.structuredClone === 'function') {
    const copy = cloneRealm.structuredClone(module);
    check(Object.getPrototypeOf(copy) === cloneRealm.WebAssembly.Module.prototype, 'clone first touch initializes target realm');
  }
  check(new WebAssembly.Memory({initial:0}) instanceof WebAssembly.Memory, 'running realm restored');
  check(WebAssembly.Global.prototype.valueOf.call(global) === 7, 'foreign value after GC');
}
let revoked;
const revocable = Proxy.revocable(function(){}, {get(target,key,receiver){
  if (key === 'prototype') {revocable.revoke();return 1;}
  return Reflect.get(target,key,receiver);
}});
try {Reflect.construct(WebAssembly.Memory,[{initial:0}],revocable.proxy);} catch(e) {revoked = e;}
check(revoked instanceof TypeError, 'revocation by prototype getter');
check(new WebAssembly.Memory({initial:0}) instanceof WebAssembly.Memory, 'constructor after revocation');
console.log('web assembly realm intrinsics');
