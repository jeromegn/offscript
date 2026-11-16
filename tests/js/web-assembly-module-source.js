// The source-phase proposal's abstract module source intrinsics are per realm.
const m=new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0]));
const source=Object.getPrototypeOf(WebAssembly.Module),proto=Object.getPrototypeOf(WebAssembly.Module.prototype);
if(source.name==='AbstractModuleSource'){
 if(typeof AbstractModuleSource!=='undefined'||source.prototype!==proto||proto===Object.prototype)throw Error('module source inheritance');
 const tag=Object.getOwnPropertyDescriptor(proto,Symbol.toStringTag).get;
 if(tag.call(m)!=='WebAssembly.Module'||tag.call({})!==undefined)throw Error('module source branding');
 if(!Function.prototype.toString.call(tag).includes('[native code]'))throw Error('native source getter');
 console.log('abstract module source ok');
}else console.log('abstract module source unavailable');
