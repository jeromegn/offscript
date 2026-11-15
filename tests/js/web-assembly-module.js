// Original binary encoder: custom UTF-8 name plus arbitrary payload bytes.
function u(n){const a=[];do{const b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function section(name,payload){const s=Array.from(new TextEncoder().encode(name));const b=u(s.length).concat(s,payload);return [0].concat(u(b.length),b)}
function check(v){if(!v)throw new Error('module reflection assertion')}
function throws(ctor,fn){let ok=false;try{fn()}catch(e){ok=e instanceof ctor}check(ok)}
const bytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(section('x',[1,2]),section('x',[3]),section('a\u{10437}b',[4]),section('na\ufffdme',[5])));
const module=new WebAssembly.Module(bytes);bytes.fill(0);
const first=WebAssembly.Module.customSections(module,'x'),second=WebAssembly.Module.customSections(module,'x');
check(first.length===2 && first[0] instanceof ArrayBuffer && first[0]!==second[0] && first!==second);
check(new Uint8Array(first[0]).join(',')==='1,2' && new Uint8Array(first[1])[0]===3);
new Uint8Array(first[0])[0]=99;check(new Uint8Array(second[0])[0]===1 && new Uint8Array(WebAssembly.Module.customSections(module,'x')[0])[0]===1);
check(WebAssembly.Module.customSections(module,'a\u{10437}b').length===1 && WebAssembly.Module.customSections(module,'na\udc01me').length===0 && WebAssembly.Module.customSections(module,'na\ufffdme').length===1);
let conversions=0;check(WebAssembly.Module.customSections(module,{toString(){conversions++;return 'x'}}).length===2 && conversions===1);
throws(TypeError,()=>WebAssembly.Module.customSections(module));throws(TypeError,()=>WebAssembly.Module.customSections({},'x'));throws(TypeError,()=>WebAssembly.Module.customSections(module,Symbol()));
const sentinel={};let same=false;try{WebAssembly.Module.customSections(module,{toString(){throw sentinel}})}catch(e){same=e===sentinel}check(same);
const exports=WebAssembly.Module.exports(module),imports=WebAssembly.Module.imports(module);check(exports.length===0 && imports.length===0 && exports!==WebAssembly.Module.exports(module));
const detached=new ArrayBuffer(8);detached.transfer();throws(WebAssembly.CompileError,()=>new WebAssembly.Module(detached));check(WebAssembly.validate(detached)===false);
check(Function.prototype.toString.call(WebAssembly.Module.customSections).includes('[native code]'));
console.log('module reflection',true,conversions);
