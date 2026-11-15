// Empty module bytes are the core magic/version header; no assembler.
const bytes=new Uint8Array([0,97,115,109,1,0,0,0]);
class Derived extends WebAssembly.Module{}
const source=new Derived(bytes);source.own='discard';
const result=structuredClone({a:source,b:source});
if(result.a===source||result.a!==result.b||!(result.a instanceof WebAssembly.Module)||result.a instanceof Derived||Object.hasOwn(result.a,'own'))throw Error('Module clone identity/prototype');
new WebAssembly.Instance(result.a);
const original=globalThis.WebAssembly;globalThis.WebAssembly=undefined;
const independent=structuredClone(source);globalThis.WebAssembly=original;
if(!(independent instanceof WebAssembly.Module)||independent===source)throw Error('clone uses captured intrinsics');
for(const value of [new WebAssembly.Instance(source),new WebAssembly.Memory({initial:0}),new WebAssembly.Table({element:'anyfunc',initial:0}),new WebAssembly.Global({value:'i32'}),new WebAssembly.Tag({parameters:[]})]){
 let rejected=false;try{structuredClone(value)}catch(e){rejected=e.name==='DataCloneError'}if(!rejected)throw Error('non-serializable Wasm resource');
}
console.log('Module structured clone true');
