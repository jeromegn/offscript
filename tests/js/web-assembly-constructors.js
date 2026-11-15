function check(v){if(!v)throw new Error('constructor assertion')}
function throws(ctor,fn){let ok=false;try{fn()}catch(e){ok=e instanceof ctor}check(ok)}
let order='';
const memory=new WebAssembly.Memory({get initial(){order+='i';return {valueOf(){order+='I';return 1.8}}},get maximum(){order+='m';return {valueOf(){order+='M';return 3}}},get shared(){order+='s';return false}});
check(order==='iImMs' && memory instanceof WebAssembly.Memory);
const before=memory.buffer,view=new Uint8Array(before);view[7]=123;
check(before.byteLength===65536 && memory.buffer===before && memory.grow(0)===1);
check(before.byteLength===0 && view.length===0 && memory.buffer!==before && new Uint8Array(memory.buffer)[7]===123);
const next=memory.buffer;check(memory.grow(1)===1 && next.byteLength===0 && memory.buffer.byteLength===131072);
const held=memory.buffer;throws(RangeError,()=>memory.grow(9));check(memory.buffer===held && held.byteLength===131072);
throws(TypeError,()=>memory.grow());throws(TypeError,()=>memory.grow(NaN));throws(TypeError,()=>memory.grow(-1));
throws(TypeError,()=>new WebAssembly.Memory({}));throws(TypeError,()=>WebAssembly.Memory({initial:0}));throws(RangeError,()=>new WebAssembly.Memory({initial:2,maximum:1}));
class DerivedMemory extends WebAssembly.Memory{}const derived=new DerivedMemory({initial:0,maximum:1});check(derived instanceof DerivedMemory && derived.buffer.byteLength===0);
// Original encoder: one imported memory, re-exported under two names.
function u(n){const a=[];do{const b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function sec(i,b){return [i].concat(u(b.length),b)}
function str(s){return u(s.length).concat(Array.from(s,c=>c.charCodeAt(0)))}
const binary=new Uint8Array([0,97,115,109,1,0,0,0].concat(sec(2,[1].concat(str('e'),str('m'),[2,1,1,3])),sec(7,[2].concat(str('m'),[2,0],str('alias'),[2,0]))));
const reexports=new WebAssembly.Instance(new WebAssembly.Module(binary),{e:{m:memory}}).exports;
check(reexports.m===memory && reexports.alias===memory && reexports.m.buffer===memory.buffer);
check(Function.prototype.toString.call(WebAssembly.Memory).includes('[native code]'));
console.log('memory constructor',true,order);
let tableOrder='';
const object={marker:19};
const table=new WebAssembly.Table({get element(){tableOrder+='e';return {toString(){tableOrder+='E';return 'externref'}}},get initial(){tableOrder+='i';return 1},get maximum(){tableOrder+='m';return 4}},object);
check(tableOrder==='eEim' && table.length===1 && table.get(0)===object);
check(table.grow(2,object)===1 && table.length===3 && table.get(2)===object);table.set(1);check(table.get(1)===undefined);
check(table.grow(1)===3 && table.get(3)===undefined);throws(RangeError,()=>table.grow(1));throws(TypeError,()=>table.get());throws(RangeError,()=>table.get(4));
const functions=new WebAssembly.Table({element:'anyfunc',initial:1,maximum:3});check(functions.get(0)===null);check(functions.grow(1)===1 && functions.get(1)===null);
throws(TypeError,()=>functions.grow(0,undefined));throws(TypeError,()=>functions.set(0,()=>{}));throws(TypeError,()=>functions.set(0,undefined));
// Original i32 identity function, declared without a memory or table.
const identityBytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(sec(1,[1,96,1,127,1,127]),sec(3,[1,0]),sec(7,[1].concat(str('id'),[0,0])),sec(10,[1,7,0,32,0,65,0,106,11])));
const identity=new WebAssembly.Instance(new WebAssembly.Module(identityBytes)).exports.id;
functions.set(0,identity);check(functions.get(0)===identity && functions.get(0)(21)===21);
class DerivedTable extends WebAssembly.Table{}check(new DerivedTable({element:'externref',initial:0}) instanceof DerivedTable);
check(Function.prototype.toString.call(WebAssembly.Table.prototype.grow).includes('[native code]'));
console.log('table constructor',true,tableOrder);
let globalOrder='';
const globalValue=new WebAssembly.Global({get mutable(){globalOrder+='m';return {}},get value(){globalOrder+='v';return {toString(){globalOrder+='V';return 'i64'}}}},{valueOf(){globalOrder+='i';return 23n}});
check(globalOrder==='mvVi' && globalValue.value===23n && globalValue.valueOf()===23n);globalValue.value=-24n;check(globalValue.value===-24n);
check(new WebAssembly.Global({value:'i64'}).value===0n && new WebAssembly.Global({value:'f64'},undefined).value===0);
const reference=new WebAssembly.Global({value:'externref',mutable:true},object);check(reference.value===object);reference.value=undefined;check(reference.value===undefined);reference.value=null;check(reference.value===null);
const functionGlobal=new WebAssembly.Global({value:'anyfunc',mutable:true},identity);check(functionGlobal.value===identity);functionGlobal.value=null;check(functionGlobal.value===null);
const immutable=new WebAssembly.Global({value:'i32'},31);let converted=false;throws(TypeError,()=>immutable.value={valueOf(){converted=true;return 0}});check(!converted && immutable.value===31);
throws(TypeError,()=>new WebAssembly.Global({value:'v128'}));throws(TypeError,()=>new WebAssembly.Global({value:'i64'},1));
class DerivedGlobal extends WebAssembly.Global{}check(new DerivedGlobal({value:'f32'},Math.PI) instanceof DerivedGlobal);
check(new WebAssembly.Global({value:'f32'},Math.PI).value===Math.fround(Math.PI));
check(Function.prototype.toString.call(WebAssembly.Global.prototype.valueOf).includes('[native code]'));
console.log('global constructor',true,globalOrder);
// Original binary: memory import and a zero-page internal grow export.
const growBinary=new Uint8Array([0,97,115,109,1,0,0,0].concat(sec(1,[1,96,0,1,127]),sec(2,[1].concat(str('e'),str('m'),[2,1,1,3])),sec(3,[1,0]),sec(7,[1].concat(str('zero'),[0,0])),sec(10,[1,6,0,65,0,64,0,11])));
const internalGrow=new WebAssembly.Instance(new WebAssembly.Module(growBinary),{e:{m:memory}}).exports.zero;
const beforeZero=memory.buffer;check(internalGrow()===2 && beforeZero.byteLength===0 && memory.buffer!==beforeZero);
console.log('internal zero grow',true);
