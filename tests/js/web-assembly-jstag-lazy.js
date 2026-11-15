// Read-only namespace data semantics also hold before the lazy facade loads.
const wasm=WebAssembly;
wasm.JSTag=17;
let strict=false;try{(function(){'use strict';wasm.JSTag=18})()}catch(e){strict=e instanceof TypeError}
if(!strict||Reflect.set(wasm,'JSTag',19)!==false)throw Error('read-only lazy JSTag');
const d=Object.getOwnPropertyDescriptor(wasm,'JSTag');
if(d.writable||d.enumerable||!d.configurable||!(d.value instanceof wasm.Tag)||wasm.JSTag!==d.value)throw Error('JSTag data descriptor');
if(!delete wasm.JSTag||Object.hasOwn(wasm,'JSTag'))throw Error('configurable JSTag');
console.log('read-only lazy JSTag true');
