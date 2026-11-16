// Original section/opcode encoder. The first struct has exactly Number's
// public shape; the i16 array has StringChars' shape. They must stay opaque.
function u(n){const a=[];do{const b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function sec(k,b){return [k].concat(u(b.length),b)}
function str(s){return u(s.length).concat(Array.from(s,c=>c.charCodeAt(0)))}
function sig(p,r){return [96].concat(u(p.length),p.flat(),u(r.length),r.flat())}
const sr=[100,0],ar=[100,1],any=[110],ext=[111],i32=[127],f64=[124],i31=[108];
const types=[[95,1,124,0],[94,119,1],sig([f64],[sr]),sig([i32],[ar]),sig([sr],[f64]),sig([ar,i32,i32],[]),sig([ar,i32],[i32]),sig([ext],[ext]),sig([ext],[any]),sig([any],[ext]),sig([ext],[i32]),sig([i32],[i31]),sig([sr],[sr]),sig([ar],[ar]),sig([],[])];
const fs=[
 ['struct',2,[32,0,251,0,0]],['array',3,[32,0,251,7,1]],['read',4,[32,0,251,2,0,0]],
 ['set',5,[32,0,32,1,32,2,251,14,1]],['get',6,[32,0,32,1,251,13,1]],
 ['roundtrip',7,[32,0,251,26,16,0,251,27]],['internal',8,[32,0,251,26]],['external',9,[32,0,251,27]],
 ['eq',10,[32,0,251,26,251,20,109]],['i31',11,[32,0,251,28]],['alias',12,[32,0]],['aliasArray',13,[32,0]]
];
let ts=[types.length],es=[fs.length+5],code=[fs.length];for(const t of types)ts.push(...t);
for(let n=0;n<fs.length;n++){es.push(...str(fs[n][0]),0,n+2);const body=[0].concat(fs[n][2],[11]);code.push(...u(body.length),...body)}
es.push(...str('table'),1,0,...str('ftable'),1,1,...str('collect'),0,0,...str('fg'),3,0,...str('atable'),1,2);
const bytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(sec(1,ts),sec(2,[2].concat(str('e'),str('gc'),[0,14],str('e'),str('alias'),[0,12])),sec(3,[fs.length].concat(fs.map(f=>f[1]))),sec(4,[3,108,1,1,3,99,14,1,1,2,99,12,1,1,1]),sec(6,[1,99,14,1,208,14,11]),sec(7,es),sec(9,[1,6,2,65,0,11,99,12,1,210,1,11]),sec(10,code)));
function check(v,m){if(!v)throw Error(m||'GC interface assertion')}
function fail(f){let hit=false;try{f()}catch(e){hit=e instanceof TypeError}check(hit)}
const collect=()=>{if(typeof JAWSM!=='undefined')JAWSM.collectGarbage();else if(typeof gc==='function')gc()};
check(WebAssembly.validate(bytes));const module=new WebAssembly.Module(bytes);check(WebAssembly.Module.imports(module).length===2);
const f=new WebAssembly.Instance(module,{e:{gc:collect,alias:value=>value}}).exports;
const object=f.struct(42.5),array=f.array(3);check(typeof object==='object'&&typeof array==='object');
for(const value of [object,array]){
 check(Object.getPrototypeOf(value)===null&&!Object.isExtensible(value)&&Reflect.ownKeys(value).length===0);
 check(value.foo===undefined&&value[0]===undefined&&Object.prototype.toString.call(value)==='[object Object]');
 fail(()=>Reflect.defineProperty(value,'foo',{value:1}));fail(()=>Reflect.deleteProperty(value,'foo'));fail(()=>Reflect.setPrototypeOf(value,null));
 fail(()=>Object.preventExtensions(value));fail(()=>Object.seal(value));fail(()=>Object.defineProperty(value,'x',{value:1}));
 const map=new Map([[value,42]]),weak=new WeakMap([[value,42]]);check(map.get(value)===42&&weak.get(value)===42);
}
check(f.read(object)===42.5&&f.alias(object)===object&&f.aliasArray(array)===array&&f.struct.name==='2');
f.set(array,1,0xd800);check(f.get(array,1)===0xd800);fail(()=>f.read(array));fail(()=>f.get(object,0));fail(()=>f.get({},0));
for(const value of [undefined,null,true,false,0,-0,42,2**30,NaN,Infinity,42n,'\uD800',Symbol('gc'),{},()=>42,object,array]){
 check(Object.is(f.roundtrip(value),value));check(Object.is(f.internal(value),value));check(Object.is(f.external(value),value));
}
check(f.eq(42)===1&&f.eq(2**30-1)===1&&f.eq(-(2**30))===1);for(const value of [undefined,null,true,false,-0,2**30,42n,'s',{},()=>42])check(f.eq(value)===0);
check(f.eq(object)===1&&f.eq(array)===1&&f.i31(2**30)===-(2**30));
check(f.table.length===1&&f.table.grow(1)===1&&f.table.get(1)===null);
f.table.set(0,42);check(f.table.get(0)===42);f.table.set(0);check(f.table.get(0)===null);
fail(()=>f.table.set(0,undefined));fail(()=>f.table.grow(0,undefined));check(f.table.grow(1,42)===2&&f.table.get(2)===42);
check(f.atable.get(0)(object)===object);
f.ftable.set(0,f.collect);check(f.ftable.get(0)===f.collect&&f.ftable.grow(1)===1&&f.ftable.get(1)===null);
f.fg.value=f.collect;check(f.fg.value===f.collect);f.fg.value=null;check(f.fg.value===null);
if(typeof f.struct.type==='function'){
 check(f.struct.type().results[0]==='(ref 0)'&&f.array.type().results[0]==='(ref 1)');
 check(f.internal.type().results[0]==='anyref'&&f.i31.type().results[0]==='i31ref');
 check(f.atable.get(0).type().parameters[0]==='(ref 0)');
 check(f.table.type().element==='i31ref'&&f.ftable.type().element==='(ref null 14)'&&f.fg.type().value==='(ref null 14)');
}
const second=new WebAssembly.Instance(module,{e:{gc:collect,alias:value=>value}}).exports;collect();check(second.read(object)===42.5&&second.alias(object)===object&&second.aliasArray(array)===array);
for(let n=0;n<8;n++){collect();check(f.alias(object)===object&&f.get(array,1)===0xd800)}
console.log('opaque GC objects and host references ok');
