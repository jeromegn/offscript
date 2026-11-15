// Seal before any read of the lazy binding; its value must remain a data property.
Object.seal(globalThis);
var descriptor=Object.getOwnPropertyDescriptor(globalThis,'WebAssembly');
if(!('value' in descriptor)||!descriptor.writable||descriptor.configurable||descriptor.enumerable)throw Error('sealed WebAssembly descriptor');
if(descriptor.value!==WebAssembly)throw Error('sealed WebAssembly identity');
console.log('sealed WebAssembly',typeof WebAssembly.Module);
