// Original core Wasm encodings, assembled below from section and instruction
// bytes. Every binary can be reproduced by running this file alone.
function u(n){var a=[];do{var b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function str(s){var a=[];for(var i=0;i<s.length;i++)a.push(s.charCodeAt(i));return u(a.length).concat(a)}
function vec(a){var r=u(a.length);for(var i=0;i<a.length;i++)r=r.concat(a[i]);return r}
function sec(id,b){return [id].concat(u(b.length),b)}
function ty(p,r){return [96].concat(vec(p.map(function(x){return [x]})),vec(r.map(function(x){return [x]})))}
function ex(n,k,i){return str(n).concat([k],u(i))}
function body(c){var b=[0].concat(c,[11]);return u(b.length).concat(b)}
function wasm(sections){var b=[0,97,115,109,1,0,0,0];for(var i=0;i<sections.length;i++)b=b.concat(sections[i]);return new Uint8Array(b)}
function assert(x,m){if(!x)throw new Error(m)}
function caught(C,f){var ok=false;try{f()}catch(e){ok=e instanceof C}assert(ok,'expected '+C.name)}
function gcNow(){if(typeof JAWSM!=='undefined')JAWSM.collectGarbage();else if(typeof gc==='function')gc()}
function instance(b,imports){return new WebAssembly.Instance(new WebAssembly.Module(b),imports).exports}
var empty=wasm([]),container=new Uint8Array(18);container.set(empty,4);
assert(WebAssembly.validate(new Uint8Array(container.buffer,4,8)),'Uint8Array window');
// Node 24.16 rejects DataView here; the specification's BufferSource includes it.
if(typeof JAWSM!=='undefined')assert(WebAssembly.validate(new DataView(container.buffer,4,8)),'DataView window');
else caught(TypeError,function(){WebAssembly.validate(new DataView(container.buffer,4,8))});
assert(WebAssembly.validate(new Uint16Array(container.buffer,4,4)),'non-byte view');
assert(WebAssembly.validate(empty.buffer),'ArrayBuffer');
var detached=empty.buffer.slice(0);structuredClone(detached,{transfer:[detached]});
assert(!WebAssembly.validate(detached),'detached validates as empty bytes');
caught(WebAssembly.CompileError,function(){new WebAssembly.Module(detached)});
caught(TypeError,function(){WebAssembly.validate([0,97,115,109,1,0,0,0])});
var oversized=new Uint8Array(8388609);assert(!WebAssembly.validate(oversized),'oversized invalid module');caught(WebAssembly.CompileError,function(){new WebAssembly.Module(oversized)});oversized=null;
console.log('buffer sources');
var numeric=instance(wasm([
 sec(1,vec([ty([126],[126]),ty([125],[125]),ty([124],[124])])),sec(3,vec([[0],[1],[2]])),
 sec(7,vec([ex('wide',0,0),ex('single',0,1),ex('double',0,2)])),sec(10,vec([body([32,0]),body([32,0]),body([32,0])]))
]));
assert(numeric.wide(-9223372036854775808n)===-9223372036854775808n,'i64 signed minimum');
assert(numeric.wide(18446744073709551615n)===-1n,'i64 modulo');
assert(numeric.wide('9223372036854775808')===-9223372036854775808n,'ToBigInt string');
assert(numeric.wide(true)===1n,'ToBigInt boolean');
caught(TypeError,function(){numeric.wide(0)});
assert(Object.is(numeric.single(-0),-0)&&Object.is(numeric.double(-0),-0),'negative zero');
assert(numeric.single(16777217)===16777216,'f32 rounding');assert(Number.isNaN(numeric.double(NaN)),'NaN');
console.log('numeric conversions');
var refs=instance(wasm([
 sec(4,[1,111,1,1,2]),sec(6,[1,111,1,208,111,11]),sec(7,vec([ex('table',1,0),ex('global',3,0)]))
]));
(function(){var value={answer:61};refs.table.set(0,value);refs.global.value=value;assert(refs.table.get(0)===value&&refs.global.value===value,'reference identity')})();
gcNow();assert(refs.table.get(0)===refs.global.value&&refs.table.get(0).answer===61,'reference roots');
refs.table.set(0,numeric.wide);refs.global.value=numeric.wide;assert(refs.table.get(0)===numeric.wide&&refs.global.value===numeric.wide,'externref function identity');
refs.table.set(0,undefined);refs.global.value=undefined;assert(refs.table.get(0)===undefined&&refs.global.value===undefined,'undefined');
refs.table.set(0,null);refs.global.value=null;assert(refs.table.get(0)===null&&refs.global.value===null,'null');
var primitives=[0,1,-1,13.25,-0,NaN,42n,true,false,'text',Symbol('external')];for(var pi=0;pi<primitives.length;pi++){refs.global.value=primitives[pi];assert(Object.is(refs.global.value,primitives[pi]),'primitive externref '+pi)}
caught(RangeError,function(){refs.table.get(2)});
// The table's function is private: it needs a host entry when exposed via get.
var privateTable=instance(wasm([
 sec(1,vec([ty([127],[127])])),sec(3,[1,0]),sec(4,[1,112,1,1,1]),
 sec(7,vec([ex('table',1,0)])),sec(9,[1,0,65,0,11,1,0]),sec(10,vec([body([32,0,65,1,106])]))
]));
var privateFunction=privateTable.table.get(0);assert(privateFunction(64)===65&&privateFunction.name==='0'&&privateFunction.length===1,'private table function host entry');
// Exercise wrapper/cache work beyond one pruning interval, including table
// lookup after collection. Function indices and aliases stay stable.
var manyTypes=[],manyExports=[],manyBodies=[],manyElements=[];
for(var fi=0;fi<192;fi++){manyTypes.push([0]);manyExports.push(ex('f'+fi,0,fi));manyBodies.push(body([32,0,65,1,106]));manyElements.push(u(fi))}
manyExports.push(ex('table',1,0));
var many=instance(wasm([sec(1,vec([ty([127],[127])])),sec(3,vec(manyTypes)),sec(4,[1,112,1].concat(u(192),u(192))),sec(7,vec(manyExports)),sec(9,[1,0,65,0,11].concat(vec(manyElements))),sec(10,vec(manyBodies))]));
gcNow();for(var fi=0;fi<192;fi++){var mf=many['f'+fi];assert(mf(fi)===fi+1&&mf.name===String(fi)&&many.table.get(fi)===mf,'large function cache '+fi)}
console.log('reference globals/tables');
var mutable=instance(wasm([sec(6,[2,126,1,66,0,11,127,0,65,2,11]),sec(7,vec([ex('wide',3,0),ex('constant',3,1)]))]));
mutable.wide.value=18446744073709551615n;assert(mutable.wide.value===-1n,'BigInt global');
caught(TypeError,function(){mutable.wide.value=1});
var converted=false;caught(TypeError,function(){mutable.constant.value={valueOf:function(){converted=true;return 9}}});assert(!converted,'immutable global rejects before conversion');
var reentrantValue={valueOf:function(){mutable.wide.value=reentrantValue;return 1n}};caught(RangeError,function(){mutable.wide.value=reentrantValue});mutable.wide.value=2n;assert(mutable.wide.value===2n,'coercion boundary depth recovers');
console.log('global mutability');
var simd=instance(wasm([
 sec(1,vec([ty([127,123],[])])),sec(3,[1,0]),sec(6,[1,127,1,65,0,11]),
 sec(7,vec([ex('call',0,0),ex('value',3,0)])),sec(10,vec([body([32,0,36,0])]))
]));
var sideEffects=0;caught(TypeError,function(){simd.call({valueOf:function(){sideEffects++;return 1}},undefined)});
assert(sideEffects===0&&simd.value.value===0,'v128 call rejected before conversion/body');
var callbackCount=0;var imported=instance(wasm([
 sec(1,vec([ty([123],[]),ty([],[])])),sec(2,vec([str('env').concat(str('callback'),[0,0])])),sec(3,[1,1]),
 sec(7,vec([ex('run',0,1)])),sec(10,vec([body([253,12].concat(new Array(16).fill(0),[16,0]))]))
]),{env:{callback:function(){callbackCount++}}});
caught(TypeError,function(){imported.run()});assert(callbackCount===0,'v128 import rejects before calling JS');
console.log('SIMD boundary rejection');
// A growing memory must detach even when the function subsequently traps,
// and even after the only Memory wrapper has become unreachable.
var growing=instance(wasm([
 sec(1,vec([ty([127],[])])),sec(3,[1,0]),sec(5,[1,1,1,2]),
 sec(7,vec([ex('growTrap',0,0),ex('memory',2,0)])),sec(10,vec([body([32,0,64,0,26,0])]))
]));
var buffer=growing.memory.buffer,trap=growing.growTrap;growing=null;gcNow();
caught(WebAssembly.RuntimeError,function(){trap(1)});assert(buffer.byteLength===0,'growth then trap detaches');
var startTrap=wasm([sec(1,vec([ty([],[])])),sec(3,[1,0]),sec(8,[0]),sec(10,vec([body([0])]))]);
caught(WebAssembly.RuntimeError,function(){instance(startTrap)});
// A start can publish a private function into an imported table and then
// throw. That function remains callable and keeps its original index/name.
var sink=instance(wasm([sec(4,[1,112,1,1,1]),sec(7,vec([ex('table',1,0)]))])).table;
var escapeStart=wasm([
 sec(1,vec([ty([],[]),ty([127],[127])])),
 sec(2,vec([str('env').concat(str('table'),[1,112,1,1,1])])),sec(3,[3,0,1,0]),sec(8,[2]),
 sec(9,[1,0,65,0,11,1,1]),sec(10,vec([body([]),body([32,0,65,1,106]),body([0])]))
]);
caught(WebAssembly.RuntimeError,function(){instance(escapeStart,{env:{table:sink}})});
assert(sink.get(0)(8)===9&&sink.get(0).name==='1','failed start reference remains callable');
console.log('growth and start traps');
// The prototype deliberately excludes Wasm GC author modules: raw externrefs
// would otherwise expose the engine's own structural GC implementation types.
var gcModule=wasm([sec(1,[1,95,1,127,1])]);
if(typeof JAWSM!=='undefined'){
 assert(!WebAssembly.validate(gcModule),'GC profile is denied');
 caught(WebAssembly.CompileError,function(){new WebAssembly.Module(gcModule)});
}else assert(WebAssembly.validate(gcModule),'Node supports the unrestricted GC profile');
var memory64Module=wasm([sec(5,[1,5,0,1])]),sharedModule=wasm([sec(5,[1,3,1,1])]);
if(typeof JAWSM!=='undefined'){assert(!WebAssembly.validate(memory64Module)&&!WebAssembly.validate(sharedModule),'memory64/shared profile is denied')}
else assert(WebAssembly.validate(memory64Module)&&WebAssembly.validate(sharedModule),'Node supports memory64/shared');
// Private compiler names are not ordinary exports in this vendored build:
// a full interface needs a per-module trust flag. Never silently miscompile.
var magic=wasm([sec(1,vec([ty([127],[127])])),sec(3,[2,0,0]),sec(7,vec([ex('func/fs_is_small_integer',0,0),ex('run',0,1)])),sec(10,vec([body([65,42]),body([32,0,16,0])]))]);
if(typeof JAWSM!=='undefined'){assert(!WebAssembly.validate(magic),'private compiler name denied');caught(WebAssembly.CompileError,function(){new WebAssembly.Module(magic)})}
else assert(instance(magic).run(4)===42,'ordinary Wasm name has no intrinsic meaning');
var annotation=wasm([sec(0,str('ferroscript.non-collecting-imports.v1'))]);
if(typeof JAWSM!=='undefined')assert(!WebAssembly.validate(annotation),'private compiler annotation denied');
else assert(WebAssembly.validate(annotation),'ordinary custom section accepted by Node');
console.log('feature profile');

// Generalized/non-nullable ref signatures are deliberately not exposed yet.
var nonnull=wasm([sec(1,[1,96,1,100,111,0]),sec(3,[1,0]),sec(6,[1,127,1,65,0,11]),sec(7,vec([ex('touch',0,0),ex('value',3,0)])),sec(10,vec([body([65,1,36,0])]))]);
if(typeof JAWSM!=='undefined'){
 if(WebAssembly.validate(nonnull)){var nr=instance(nonnull);caught(TypeError,function(){nr.touch({})});assert(nr.value.value===0,'unsupported ref rejects before execution')}
 else caught(WebAssembly.CompileError,function(){new WebAssembly.Module(nonnull)});
}else {var nr=instance(nonnull);nr.touch({});assert(nr.value.value===1,'Node non-null reference');caught(TypeError,function(){nr.touch(null)})}
// A late bad resource import must charge the store budget before an earlier
// function import allocates a trampoline. Otherwise repeated failures retain
// unbounded callbacks. Node has no prototype's conservative attempt quota.
var failedModule=new WebAssembly.Module(wasm([sec(1,vec([ty([],[])])),sec(2,vec([str('env').concat(str('f'),[0,0]),str('env').concat(str('value'),[3,127,1])]))]));
for(var attempt=0;attempt<64;attempt++)caught(WebAssembly.LinkError,function(){new WebAssembly.Instance(failedModule,{env:{f:function(){},value:{}}})});
var emptyModule=new WebAssembly.Module(empty);
assert(new WebAssembly.Instance(emptyModule) instanceof WebAssembly.Instance,'failed links do not consume instance slots');
