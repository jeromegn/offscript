'use strict';
function check(value, message) { if (!value) throw new Error(message); }
function fails(f) { try { f(); return 'none'; } catch (e) { return e.name; } }
function points(s) { return Array.from(s, c => c.codePointAt(0).toString(16)).join(','); }
function decode(bytes, options) { return new TextDecoder('utf8', options).decode(new Uint8Array(bytes)); }
const decoder = new TextDecoder();
console.log('metadata', TextDecoder.name, TextDecoder.length, decoder.encoding, decoder.fatal, decoder.ignoreBOM,
  decoder instanceof TextDecoder, Object.prototype.toString.call(decoder));
for (const name of ['decode', 'encoding', 'fatal', 'ignoreBOM']) {
  const d=Object.getOwnPropertyDescriptor(TextDecoder.prototype,name), f=d.get||d.value;
  console.log(name,f.name,f.length,d.enumerable,d.configurable,d.writable);
}
const gd=Object.getOwnPropertyDescriptor(globalThis,'TextDecoder');
console.log('global',gd.writable,gd.enumerable,gd.configurable);
console.log('prototype',Object.getPrototypeOf(TextDecoder)===Function.prototype,Object.getPrototypeOf(TextDecoder.prototype)===Object.prototype,Object.getOwnPropertyDescriptor(TextDecoder,'prototype').writable);
console.log('tag',JSON.stringify(Object.getOwnPropertyDescriptor(TextDecoder.prototype,Symbol.toStringTag)));
for(const label of ['utf-8','utf8','unicode-1-1-utf-8','unicode11utf8','unicode20utf8','x-unicode20utf8',' \t\n\f\rUtF-8\r '])console.log('label',new TextDecoder(label).encoding);
for(const label of ['', 'utf_8','unknown','\u00a0utf8','utf8\u000b',null,Symbol()])console.log('bad label',fails(()=>new TextDecoder(label)));
console.log('constructor',fails(()=>TextDecoder()),new TextDecoder(undefined,{fatal:1,ignoreBOM:'yes'}).fatal,new TextDecoder(undefined,{fatal:1,ignoreBOM:'yes'}).ignoreBOM);
for(const value of [3,'s',true,Symbol(),null,undefined])console.log('options',fails(()=>new TextDecoder('utf8',value)),fails(()=>decoder.decode(undefined,value)));
console.log('brand',fails(()=>decoder.decode.call({})),fails(()=>Object.getOwnPropertyDescriptor(TextDecoder.prototype,'encoding').get.call({})));
for(const value of [null,3,'s',{},[65]])console.log('input',fails(()=>decoder.decode(value)));
console.log('empty',JSON.stringify(decoder.decode()),JSON.stringify(decoder.decode(new ArrayBuffer(0))));
const invalid=[[],[0x41],[0x80],[0xbf],[0xc0,0xaf],[0xc1,0xbf],[0xc2],[0xc2,0x20],[0xc2,0x80],[0xdf,0xbf],
 [0xe0],[0xe0,0xa0],[0xe0,0x9f,0x80],[0xe0,0xa0,0x80],[0xe1,0x80],[0xe1,0x80,0x41],[0xe1,0x41,0x80],
 [0xed,0x9f,0xbf],[0xed,0xa0,0x80],[0xed,0xbf,0xbf],[0xef,0xbf,0xbf],[0xf0],[0xf0,0x90],[0xf0,0x90,0x80],
 [0xf0,0x8f,0xbf,0xbf],[0xf0,0x90,0x80,0x80],[0xf1,0x80,0x41,0x80],[0xf4,0x8f,0xbf,0xbf],
 [0xf4,0x90,0x80,0x80],[0xf5,0x80,0x80,0x80],[0xf8,0x80,0x80,0x80,0x80],[0xff],[0xfe],
 [0xe1,0x80,0xc2,0xa0],[0xef,0xbb,0xbf],[0xef,0xbb,0xbf,0xef,0xbb,0xbf,0x41]];
for(const bytes of invalid) console.log('invalid',bytes.join(','),points(decode(bytes)),fails(()=>decode(bytes,{fatal:true})));
let singles='';for(let i=0;i<256;i++)singles+=points(decode([i]))+';';console.log('single bytes',singles);
const encoder = new TextEncoder();
const mixed='Aé中😀Z';const bytes=encoder.encode(mixed);
for(let split=0;split<=bytes.length;split++) {
 const d=new TextDecoder();const text=d.decode(bytes.subarray(0,split),{stream:true})+d.decode(bytes.subarray(split));
 check(text===mixed,'split '+split);console.log('split',split,points(text));
}
for(const sequence of invalid)for(let split=0;split<=sequence.length;split++){
 const b=new Uint8Array(sequence),d=new TextDecoder("utf8",{ignoreBOM:true});
 check(d.decode(b.subarray(0,split),{stream:true})+d.decode(b.subarray(split))===decode(sequence,{ignoreBOM:true}),'invalid split');
}
console.log('invalid splits ok');
for(const ignoreBOM of [false,true]) {
 const b=encoder.encode('\ufeffA\ufeffB'),d=new TextDecoder('utf8',{ignoreBOM});let out='';
 for(let i=0;i<b.length;i++)out+=d.decode(b.subarray(i,i+1),{stream:true});out+=d.decode();
 console.log('bom',ignoreBOM,points(out),points(d.decode(b)),points(d.decode(b)));
}
for(const fatal of [false,true]) {
 const d=new TextDecoder('utf8',{fatal});console.log('flush',fatal,JSON.stringify(d.decode(new Uint8Array([0xe1,0x80]),{stream:true})),fails(()=>d.decode()),points(d.decode(new Uint8Array([65]))));
 const e=new TextDecoder('utf8',{fatal});console.log('recover',fatal,fails(()=>e.decode(new Uint8Array([0xff]),{stream:true})),points(e.decode(new Uint8Array([66]))));
}
const buffer=new ArrayBuffer(bytes.length+6);const backing=new Uint8Array(buffer);backing.set(bytes,3);
console.log('views',points(decoder.decode(new Uint8Array(buffer,3,bytes.length))),points(decoder.decode(new DataView(buffer,3,bytes.length))));
const ab=new ArrayBuffer(4);new Uint8Array(ab).set([65,66,67,68]);
for(const view of [ab,new Uint16Array(ab),new Int32Array(ab),new Float32Array(ab),new DataView(ab,1,2)]) console.log('buffer source',points(decoder.decode(view)));
for(const type of ['buffer','typed','data']) {
 const b=new ArrayBuffer(4);const v=type==='buffer'?b:type==='typed'?new Uint8Array(b):new DataView(b);b.transfer();
 console.log('detached',type,JSON.stringify(decoder.decode(v)));
}
for(const text of ['a'.repeat(1048576),'Aé中😀'.repeat(65536)]) {
 const output=decoder.decode(encoder.encode(text));check(output===text,'large decode');console.log('large',output.length,output.slice(0,5));
}
class DerivedDecoder extends TextDecoder {}
console.log('subclass',new DerivedDecoder() instanceof DerivedDecoder,new DerivedDecoder().decode(new Uint8Array([65])));
const saved=TextDecoder;globalThis.TextDecoder=42;console.log('replace',TextDecoder);globalThis.TextDecoder=saved;
console.log('decoder ok');
for (const label of ['utf-16le','csunicode','iso-10646-ucs-2','ucs-2','unicode','unicodefeff','utf-16',' \tUTF-16LE ']) console.log('utf16 label',new TextDecoder(label).encoding);
const utf16Cases=[[],[65,0],[233,0],[45,78],[61,216,0,222],[0,216],[0,220],[0,216,1],[0,216,65,0],[0,216,0,216],[255],[255,254,65,0],[255,254,255,254,65,0]];
for(const sequence of utf16Cases) {
 const b=new Uint8Array(sequence);
 console.log('utf16',sequence.join(','),points(new TextDecoder('utf-16le').decode(b)),fails(()=>new TextDecoder('utf-16le',{fatal:true}).decode(b)));
 for(let split=0;split<=b.length;split++) {
  const d=new TextDecoder('utf-16le',{ignoreBOM:true});
  check(d.decode(b.subarray(0,split),{stream:true})+d.decode(b.subarray(split))===new TextDecoder('utf-16le',{ignoreBOM:true}).decode(b),'utf16 split');
 }
}
console.log('utf16 splits ok');
for(const change of ['write','detach','grow','shrink']){
 const b=new ArrayBuffer(4,{maxByteLength:8}),v=new Uint8Array(b);v.fill(65);
 const r=new TextDecoder().decode(v,{get stream(){if(change==='write')v[0]=66;if(change==='detach')b.transfer();if(change==='grow')b.resize(8);if(change==='shrink')b.resize(2);return false;}});
 console.log('stream getter',change,points(r));
}
for(const type of ['typed','data']) {
 const b=new ArrayBuffer(8,{maxByteLength:16}),v=type==='typed'?new Uint8Array(b,4,4):new DataView(b,4,4);b.resize(2);
 console.log('out of bounds',type,JSON.stringify(new TextDecoder().decode(v)));
}
if (typeof SharedArrayBuffer === 'function') {
 const b=new SharedArrayBuffer(5),v=new Uint8Array(b);v.set([65,195,169,66,67]);
 console.log('shared',points(new TextDecoder().decode(b)),points(new TextDecoder().decode(v.subarray(1,3))),points(new TextDecoder().decode(new DataView(b,1,2))));
}
let seed=1234567, hash=0;
for(let sample=0;sample<512;sample++) {
 const n=sample%13,b=new Uint8Array(n);
 for(let i=0;i<n;i++){seed=(Math.imul(seed,1664525)+1013904223)|0;b[i]=seed>>>24;}
 const full=new TextDecoder('utf8',{ignoreBOM:true}).decode(b);
 for(let split=0;split<=n;split++) {
  const d=new TextDecoder('utf8',{ignoreBOM:true});
  const value=d.decode(b.subarray(0,split),{stream:true})+d.decode(b.subarray(split));
  check(value===full,'random split');
  for(let i=0;i<value.length;i++)hash=(Math.imul(hash,31)+value.charCodeAt(i))|0;
 }
}
console.log('random splits',hash);
for(const array of [new Float32Array([1,2]),new Float64Array([1,2]),new Int32Array([0x41424344,0x45464748])]) {
 console.log('wide storage',points(new TextDecoder().decode(array)),points(new TextDecoder().decode(new Uint8Array(array.buffer,3,3))));
}
const utf16Fatal=new TextDecoder('utf-16le',{fatal:true});
utf16Fatal.decode(new Uint8Array([0,216]),{stream:true});
console.log('utf16 fatal recovery',fails(()=>utf16Fatal.decode(new Uint8Array([0,220,0,220]),{stream:true})),points(utf16Fatal.decode(new Uint8Array([65,0]))));
const constructorOrder=[];
const DecoderTarget=new Proxy(function(){},{get(target,key,receiver){if(key==='prototype')constructorOrder.push('prototype');return Reflect.get(target,key,receiver);}});
const constructed=Reflect.construct(TextDecoder,[{toString(){constructorOrder.push('label');return 'utf8';}},{get fatal(){constructorOrder.push('fatal');return false;},get ignoreBOM(){constructorOrder.push('bom');return false;}}],DecoderTarget);
check(constructorOrder[0]==='prototype' && constructorOrder[1]==='label','prototype before conversion');
console.log('constructor prototype',Object.getPrototypeOf(constructed)===DecoderTarget.prototype,constructed instanceof DecoderTarget,TextDecoder.prototype.decode.call(constructed,new Uint8Array([65])));
check(constructorOrder.filter(x=>x==='prototype').length===3,'one construction lookup plus two explicit prototype checks');
const DecoderBound=TextDecoder.bind(null,'utf8');
const decoderBound=new DecoderBound();
console.log('bound decoder',decoderBound instanceof TextDecoder,decoderBound.decode(new Uint8Array([65])));
function NullDecoderTarget(){};NullDecoderTarget.prototype=null;
const nullDecoder=Reflect.construct(TextDecoder,[],NullDecoderTarget);
console.log('null prototype decoder',Object.getPrototypeOf(nullDecoder)===Object.prototype,TextDecoder.prototype.decode.call(nullDecoder,new Uint8Array([65])));
for(const label of ['utf8','utf-16le'])for(const prefix of [false,true]) {
 const d=new TextDecoder(label,{fatal:true});
 if(prefix)d.decode(new Uint8Array(label==='utf8'?[65]:[65,0]),{stream:true});
 const error=fails(()=>d.decode(new Uint8Array(label==='utf8'?[65,255]:[65,0,0,220]),{stream:true}));
 const after=d.decode(new Uint8Array(label==='utf8'?[239,187,191,66]:[255,254,66,0]));
 console.log('fatal bom recovery',label,prefix,error,points(after));
}
