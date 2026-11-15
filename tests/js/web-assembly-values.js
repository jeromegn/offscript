// Original numeric result/global-import encodings.
function u(n){let a=[];do{let b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function sec(i,p){return [i].concat(u(p.length),p)}
function str(s){return u(s.length).concat(Array.from(s,c=>c.charCodeAt(0)))}
function mod(p){return new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0].concat(...p)))}
function body(c){return u(c.length+2).concat(0,c,11)}
function assert(v){if(!v)throw Error('Wasm values assertion')}
function throws(C,f){try{f()}catch(e){assert(e instanceof C);return}throw Error('missing exception')}
let f64=new Uint8Array(8);new DataView(f64.buffer).setFloat64(0,1.5,true);
let source=mod([sec(1,[1,96,0,3,127,126,124]),sec(2,[1].concat(str('e'),str('f'),[0,0])),sec(3,[2,0,0]),sec(7,[2].concat(str('multi'),[0,1],str('call'),[0,2])),sec(10,[2].concat(body([65,7,66,126,68].concat(Array.from(f64))),body([16,0])))]);
let count=0,conversions='';
let e=new WebAssembly.Instance(source,{e:{f(){return {[Symbol.iterator](){let i=0;return {next(){count++;return i<3?{value:[{valueOf(){conversions+='a';return 9}},-3n,2.5][i++],done:false}:{done:true}}}}}}}}).exports;
let a=e.multi();assert(Array.isArray(a)&&a.length===3&&a[0]===7&&a[1]===-2n&&a[2]===1.5);
let b=e.call();assert(b[0]===9&&b[1]===-3n&&b[2]===2.5&&count===4&&conversions==='a');
let short=new WebAssembly.Instance(source,{e:{f(){return [1,2n]}}}).exports;
throws(TypeError,()=>short.call());
let sentinel={};let failing=new WebAssembly.Instance(source,{e:{f(){return {[Symbol.iterator](){throw sentinel}}}}}).exports;
try{failing.call();throw Error('missing sentinel')}catch(e){assert(e===sentinel)}
for(let type of [127,126,125,124]){
 let m=mod([sec(2,[1].concat(str('e'),str('g'),[3,type,0])),sec(7,[1].concat(str('g'),[3,0]))]);
 let input=type===126?17n:17.25;
 throws(WebAssembly.LinkError,()=>new WebAssembly.Instance(m,{e:{g:{valueOf(){return 17}}}}));
 let out=new WebAssembly.Instance(m,{e:{g:input}}).exports.g;
 assert(out.value===(type===126?17n:type===127?17:17.25));
 let glob=new WebAssembly.Global({value:type===126?'i64':type===127?'i32':type===125?'f32':'f64'},type===126?5n:5);
 assert(new WebAssembly.Instance(m,{e:{g:glob}}).exports.g===glob);
}
let original=e.multi;
let reexport=mod([sec(1,[1,96,0,3,127,126,124]),sec(2,[1].concat(str('e'),str('f'),[0,0])),sec(7,[1].concat(str('alias'),[0,0]))]);
assert(new WebAssembly.Instance(reexport,{e:{f:original}}).exports.alias===original);
console.log('multivalue and primitive globals',true);
