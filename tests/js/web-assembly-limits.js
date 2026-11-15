// Original LEB/section encoders; no assembler output or third-party test source.
function u(n){let a=[];do{let b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function sec(i,p){return [i].concat(u(p.length),p)}
function name(s){return u(s.length).concat(Array.from(s,c=>c.charCodeAt(0)))}
function module(parts){return new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0].concat(...parts)))}
function limits(max){return max===undefined?[0,0]:[1,0].concat(u(max))}
function resource(kind,max,imported,grow){
 let type=kind===1?[112]:[],parts=[];
 if(grow)parts.push(sec(1,[1,96,1,127,1,127]));
 if(imported)parts.push(sec(2,[1].concat(name('e'),name('r'),[kind],type,limits(max))));
 if(grow)parts.push(sec(3,[1,0]));
 if(!imported)parts.push(sec(kind===1?4:5,[1].concat(type,limits(max))));
 let exports=[1].concat(name('r'),[kind,0]);
 if(grow)exports=[2].concat(name('r'),[kind,0],name('grow'),[0,0]);
 parts.push(sec(7,exports));
 if(grow){let code=kind===2?[0,32,0,64,0,11]:[0,208,112,32,0,252,15,0,11];parts.push(sec(10,[1].concat(u(code.length),code)))}
 return module(parts);
}
function assert(v){if(!v)throw Error('Wasm limits assertion')}
function throws(C,f){try{f()}catch(e){assert(e instanceof C);return}throw Error('missing '+C.name)}
function create(kind,max){return kind===2?new WebAssembly.Memory(max===undefined?{initial:0}:{initial:0,maximum:max}):new WebAssembly.Table(max===undefined?{initial:0,element:'anyfunc'}:{initial:0,maximum:max,element:'anyfunc'})}
for(let kind of [2,1]){
 let required=resource(kind,2,true,false),unbounded=resource(kind,undefined,true,false);
 for(let exported of [false,true]){
  let supplied=max=>exported?new WebAssembly.Instance(resource(kind,max,false,false)).exports.r:create(kind,max);
  throws(WebAssembly.LinkError,()=>new WebAssembly.Instance(required,{e:{r:supplied(undefined)}}));
  throws(WebAssembly.LinkError,()=>new WebAssembly.Instance(required,{e:{r:supplied(3)}}));
  for(let max of [1,2])assert(new WebAssembly.Instance(required,{e:{r:supplied(max)}}).exports.r!==undefined);
  for(let max of [undefined,1,3])assert(new WebAssembly.Instance(unbounded,{e:{r:supplied(max)}}).exports.r!==undefined);
 }
 let object=create(kind,2),e=new WebAssembly.Instance(resource(kind,2,true,true),{e:{r:object}}).exports;
 assert(object.grow(1)===0 && e.grow(1)===1 && e.grow(1)===-1);
 throws(RangeError,()=>object.grow(1));
 assert(kind===2?object.buffer.byteLength===131072:object.length===2);
}
// Importing aliases consumes no committed-byte or element quota again.
let mem=create(2,undefined),table=create(1,undefined);
for(let i=0;i<20;i++){
 assert(new WebAssembly.Instance(resource(2,undefined,true,false),{e:{r:mem}}).exports.r===mem);
 assert(new WebAssembly.Instance(resource(1,undefined,true,false),{e:{r:table}}).exports.r===table);
}
if(globalThis.__wasmLimiterTest){
 for(let kind of [2,1]){
  let object=create(kind,7),e=new WebAssembly.Instance(resource(kind,7,true,true),{e:{r:object}}).exports;
  assert(e.grow(1)===0 && e.grow(1)===-1);throws(RangeError,()=>object.grow(1));
 }
}else{
 let a=create(2,undefined),b=create(2,undefined),c=create(2,undefined);
 if(typeof JAWSM!=='undefined'){
  assert(a.grow(4096)===0&&b.grow(4094)===0);throws(RangeError,()=>a.grow(1));throws(RangeError,()=>c.grow(1));
  let t=create(1,undefined);assert(t.grow(99998)===0);throws(RangeError,()=>t.grow(1));
  let empty=module([]),accepted=0,stopped=false;
  for(let i=0;i<300;i++){try{new WebAssembly.Instance(empty);accepted++}catch(e){assert(e instanceof WebAssembly.LinkError);stopped=true;break}}
  assert(accepted>100&&stopped);
 }
}
console.log('logical limits and quotas',true);
