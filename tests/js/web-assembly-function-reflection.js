// Node 24 exposes typed functions behind --experimental-wasm-type-reflection.
// Its ordinary run still records the supported-feature decision explicitly.
function check(v){if(!v)throw Error('typed function assertion')}
function throws(C,f){let hit=false;try{f()}catch(e){hit=e instanceof C}check(hit)}
if(typeof JAWSM!=='undefined')check(typeof WebAssembly.Function==='function');
if(typeof WebAssembly.Function==='function'){
 const C=WebAssembly.Function;check(C.name==='Function');if(typeof JAWSM!=='undefined')check(C.length===2);
 const signature={parameters:['i32','i32'],results:['i32']},callback=(a,b)=>a+b;
 const f=new C(signature,callback);check(f instanceof C&&f(20,22)===42);throws(TypeError,()=>new f());throws(TypeError,()=>C(signature,callback));
 check(f.type().parameters.join()==='i32,i32'&&f.type().results.join()==='i32');const type=f.type();type.parameters.length=0;check(f.type().parameters.length===2);
 const binary=new Uint8Array([0,97,115,109,1,0,0,0,1,7,1,96,2,127,127,1,127,2,7,1,1,101,1,102,0,0,7,5,1,1,102,0,0]);
 const forwarded=new WebAssembly.Instance(new WebAssembly.Module(binary),{e:{f}}).exports.f;check(forwarded===f&&forwarded(20,22)===42);
 const object={answer:42},reference=new C({parameters:['externref'],results:['externref']},value=>value);check(reference(object)===object&&reference(undefined)===undefined&&reference(null)===null);
 const table=new WebAssembly.Table({element:'anyfunc',initial:1});table.set(0,f);check(table.get(0)===f);
 const bigint=new C({parameters:['i64'],results:['i64']},x=>x+1n);check(bigint(41n)===42n);throws(TypeError,()=>bigint(41));
 const sentinel=new Error('typed import');const throwing=new C({parameters:[],results:[]},()=>{throw sentinel});let caught;try{throwing()}catch(e){caught=e}check(caught===sentinel);
 for(const bad of [{parameters:[]},{results:[]},{parameters:['bad'],results:[]},{parameters:[1],results:[]}])throws(TypeError,()=>new C(bad,callback));
 for(const bad of [undefined,0,{},null])throws(TypeError,()=>new C(signature,bad));
 if(typeof JAWSM!=='undefined')JAWSM.collectGarbage();check(table.get(0)===f&&f(1,2)===3);
 console.log('typed WebAssembly functions ok');
}else console.log('typed WebAssembly functions unavailable');
