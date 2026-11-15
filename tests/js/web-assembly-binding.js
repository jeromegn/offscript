// Native lazy data property: reflection must see the standard data descriptor.
function assert(x){if(!x)throw Error('WebAssembly binding assertion')}
var descriptor=Object.getOwnPropertyDescriptor(globalThis,'WebAssembly');
assert('value' in descriptor&&!('get' in descriptor));
assert(descriptor.writable&&!descriptor.enumerable&&descriptor.configurable);
var WA=descriptor.value;
assert(WA===WebAssembly&&Object.create(globalThis).WebAssembly===WA);
assert(Object.prototype.__lookupGetter__.call(globalThis,'WebAssembly')===undefined);
assert(!Object.getOwnPropertyDescriptor(WA,'Module').enumerable);
var original=WA;WebAssembly=17;assert(WebAssembly===17);WebAssembly=original;
assert(delete globalThis.WebAssembly);assert(typeof WebAssembly==='undefined');
Object.defineProperty(globalThis,'WebAssembly',{value:WA,writable:true,configurable:true});
Object.seal(globalThis);
assert(WebAssembly===WA&&!Object.getOwnPropertyDescriptor(globalThis,'WebAssembly').configurable);
Object.freeze(globalThis);
assert(WebAssembly===WA&&!Object.getOwnPropertyDescriptor(globalThis,'WebAssembly').writable);
console.log('WebAssembly binding',Object.prototype.toString.call(WA),typeof WA.validate);
