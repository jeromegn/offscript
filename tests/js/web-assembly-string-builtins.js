// Original binary encoder. All modules below consist of a signature, one
// function/global import and its re-export; no external assembler is used.
function u(n){const a=[];do{const b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function sec(k,b){return [k].concat(u(b.length),b)}
function text(s){const a=Array.from(new TextEncoder().encode(s));return u(a.length).concat(a)}
const header=[0,97,115,109,1,0,0,0], ext=0x6f, nonnull=[0x64,ext], i32=0x7f;
function fun(name,params,result){const p=params.flat(),t=[1,96].concat(u(params.length),p,[1],result);return new Uint8Array(header.concat(sec(1,t),sec(2,[1].concat(text('wasm:js-string'),text(name),[0,0])),sec(7,[1].concat(text('f'),[0,0]))))}
function constant(namespace,name,mutable=false,type=[ext]){return new Uint8Array(header.concat(sec(2,[1].concat(text(namespace),text(name),[3],type,[mutable?1:0])),sec(7,[1].concat(text('g'),[3,0]))))}
function check(v){if(!v)throw Error('string builtin assertion')}
function throws(C,f){let hit=false;try{f()}catch(e){hit=e instanceof C}check(hit)}
const opts={builtins:['js-string']};
function builtin(name,params,result){const bytes=fun(name,params,result);check(WebAssembly.validate(bytes,opts));const m=new WebAssembly.Module(bytes,opts);check(WebAssembly.Module.imports(m).length===0);return new WebAssembly.Instance(m).exports.f}
const cast=builtin('cast',[ext],nonnull),test=builtin('test',[ext],[i32]);
const fromCharCode=builtin('fromCharCode',[i32],nonnull),fromCodePoint=builtin('fromCodePoint',[i32],nonnull);
const charCodeAt=builtin('charCodeAt',[ext,i32],[i32]),codePointAt=builtin('codePointAt',[ext,i32],[i32]);
const length=builtin('length',[ext],[i32]),concat=builtin('concat',[ext,ext],nonnull),substring=builtin('substring',[ext,i32,i32],nonnull);
const equals=builtin('equals',[ext,ext],[i32]),compare=builtin('compare',[ext,ext],[i32]);
for(const s of ['', 'abc', '\uD800', '\u{1f600}', 'x'.repeat(2000)]){check(cast(s)===s&&test(s)===1&&length(s)===s.length);check(equals(s,s)===1&&compare(s,s)===0)}
for(const v of [null,undefined,{},new String('x'),1,1n,()=>{}]){check(test(v)===0);throws(WebAssembly.RuntimeError,()=>cast(v));throws(WebAssembly.RuntimeError,()=>length(v))}
check(fromCharCode(0x10041)==='A'&&fromCharCode(-1)==='\uFFFF');check(fromCodePoint(0x1f600)==='\u{1f600}');
throws(WebAssembly.RuntimeError,()=>fromCodePoint(-1));throws(WebAssembly.RuntimeError,()=>fromCodePoint(0x110000));
check(charCodeAt('\u{1f600}',0)===0xd83d&&codePointAt('\u{1f600}',0)===0x1f600&&codePointAt('\u{1f600}',1)===0xde00);
for(const at of [-1,2,0x7fffffff])throws(WebAssembly.RuntimeError,()=>charCodeAt('ab',at));
check(concat('ab','cd')==='abcd'&&substring('abcd',1,3)==='bc'&&substring('abcd',3,1)===''&&substring('abcd',1,-1)==='bcd');
check(equals(null,null)===1&&equals(null,'')===0&&equals('',null)===0);throws(WebAssembly.RuntimeError,()=>equals(null,{}));
check(compare('a','b')===-1&&compare('b','a')===1);
for(const bytes of [fun('cast',[ext],[ext]),fun('length',[nonnull],[i32])]){check(!WebAssembly.validate(bytes,opts));throws(WebAssembly.CompileError,()=>new WebAssembly.Module(bytes,opts))}
const bad=fun('length',[i32],[i32]);check(!WebAssembly.validate(bad,opts));throws(WebAssembly.CompileError,()=>new WebAssembly.Module(bad,opts));
for(const namespace of ['',"'",'constants'])for(const value of ['', '\0','\u{1f600}','x'.repeat(100000)])for(const type of [[ext],nonnull]){
 const bytes=constant(namespace,value,false,type),options={importedStringConstants:namespace};check(WebAssembly.validate(bytes,options));const m=new WebAssembly.Module(bytes,options);check(WebAssembly.Module.imports(m).length===0);check(new WebAssembly.Instance(m).exports.g.value===value);
}
const mutable=constant('s','text',true);check(!WebAssembly.validate(mutable,{importedStringConstants:'s'}));throws(WebAssembly.CompileError,()=>new WebAssembly.Module(mutable,{importedStringConstants:'s'}));
let gets=0;const stable=constant('s','snapshot');const m=new WebAssembly.Module(stable,{get importedStringConstants(){gets++;stable.fill(255);return 's'}});check(gets===1&&new WebAssembly.Instance(m).exports.g.value==='snapshot');
(async()=>{const bytes=constant('s','async'),options={importedStringConstants:'s'};const m=await WebAssembly.compile(bytes,options);check(new WebAssembly.Instance(m).exports.g.value==='async');const pair=await WebAssembly.instantiate(bytes,{},options);check(pair.instance.exports.g.value==='async');const response=new Response(bytes,{headers:{'Content-Type':'application/wasm'}});check((await WebAssembly.instantiateStreaming(response,{},options)).instance.exports.g.value==='async');console.log('wasm string builtins and constants ok')})();
