// Original, reproducible Wasm binaries: unsigned LEB128 and the core binary
// section/opcode encodings below. No WAT assembler or downloaded fixtures.
function u(n){var out=[];do{var b=n&127;n=Math.floor(n/128);out.push(b|(n?128:0))}while(n);return out}
function text(s){var a=[];for(var i=0;i<s.length;i++)a.push(s.charCodeAt(i));return u(a.length).concat(a)}
function vector(a){var out=u(a.length);for(var i=0;i<a.length;i++)out=out.concat(a[i]);return out}
function section(id,data){return [id].concat(u(data.length),data)}
function type(p,r){return [96].concat(vector(p.map(function(x){return [x]})),vector(r.map(function(x){return [x]})))}
function body(code){var data=[0].concat(code,[11]);return u(data.length).concat(data)}
function exp(name,kind,index){return text(name).concat([kind],u(index))}
function assert(v,msg){if(!v)throw new Error(msg)}
function caught(C,f){var ok=false;try{f()}catch(e){ok=e instanceof C}assert(ok,'expected '+C.name)}
function collect(){if(typeof JAWSM!=='undefined')JAWSM.collectGarbage();else if(typeof gc==='function')gc()}
var types=[type([127,127],[127]),type([126],[126]),type([125],[125]),type([124],[124]),type([127],[127]),type([],[127]),type([111],[]),type([],[111]),type([],[]),type([127,127],[]),type([111],[111])];
var importTypes=[0,1,2,3,4,8,8],importNames=['i32','i64','f32','f64','callback','thrower','collect'];
var imports=importNames.map(function(n,i){return text('env').concat(text(n),[0],u(importTypes[i]))});
var functionTypes=[0,0,1,2,3,4,4,9,5,0,6,7,8,8,8,4,10];
var codes=[
 [32,0,32,1,106], // 7: add
 [32,0,32,1,16,0], // 8: imported i32
 [32,0,16,1], [32,0,16,2], [32,0,16,3], // 9..11: i64/f32/f64 imports
 [32,0,16,4], // 12: JS callback, which re-enters Wasm
 [32,0,45,0,0], // 13: load8
 [32,0,32,1,58,0,0], // 14: store8
 [35,0], // 15: mutable global
 [32,0,32,1,65,0,17,0,0], // 16: call_indirect through table 0
 [32,0,36,1], [35,1], // 17..18: hold/get externref in global 1
 [0], [16,5], [16,6], // 19..21: trap, JS throw, force GC
 [32,0,64,0], // 22: in-Wasm memory.grow
 [16,6,32,0] // 23: an externref local stays live over GC in a JS import
];
var exports=[exp('add',0,7),exp('alias',0,7),exp('i32',0,8),exp('i64',0,9),exp('f32',0,10),exp('f64',0,11),exp('reenter',0,12),exp('load',0,13),exp('store',0,14),exp('globalValue',0,15),exp('indirect',0,16),exp('hold',0,17),exp('held',0,18),exp('trap',0,19),exp('thrower',0,20),exp('collect',0,21),exp('grow',0,22),exp('local',0,23),exp('memory',2,0),exp('global',3,0),exp('table',1,0)];
var bytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(
 section(1,vector(types)),section(2,vector(imports)),section(3,vector(functionTypes.map(u))),
 section(4,[1,112,1,1,3]), // funcref table, min 1 max 3
 section(5,[1,1,1,3]), // memory, min 1 max 3 pages
 section(6,[2,127,1,65,7,11,111,1,208,111,11]), // i32 and externref mutable globals
 section(7,vector(exports)),section(9,[1,0,65,0,11,1,7]), // table[0] = add
 section(10,vector(codes.map(body)))
));
assert(WebAssembly.validate(bytes),'validate good');
assert(!WebAssembly.validate(new Uint8Array([1,2,3])),'validate bad');
caught(WebAssembly.CompileError,function(){new WebAssembly.Module(new Uint8Array([1,2,3]))});
var module=new WebAssembly.Module(bytes);
for(var C of [WebAssembly.Module,WebAssembly.Instance,WebAssembly.Memory,WebAssembly.Table,WebAssembly.Global,WebAssembly.CompileError,WebAssembly.LinkError,WebAssembly.RuntimeError])assert(C.toString().indexOf('[native code]')>=0,'native constructor text');
console.log('module',WebAssembly.Module.imports(module).length,WebAssembly.Module.exports(module).length);
var e,thrown=new Error('original import exception'),stack=thrown.stack;
var env={i32:function(a,b){return a+b},i64:function(a){return a+2n},f32:function(a){return a+0.25},f64:function(a){return a+0.5},callback:function(n){return n===0?0:e.reenter(n-1)+1},thrower:function(){throw thrown},collect:collect};
caught(WebAssembly.LinkError,function(){new WebAssembly.Instance(module,{env:{}})});
var instance=new WebAssembly.Instance(module,{env:env});e=instance.exports;
assert(e.add===e.alias,'function alias identity');assert(e.add.name==='7'&&e.add.length===2,'function metadata');
assert(e.add.toString().indexOf('[native code]')>=0,'native stringification');
caught(TypeError,function(){new e.add()});
console.log('numbers',e.add(20,22),e.i32(4,5),String(e.i64(9007199254740993n)),e.f32(1.5),e.f64(2.25));
caught(TypeError,function(){e.i64(1)});
assert(e.add(4294967295,2)===1&&e.add(-4294967297,0)===-1,'i32 modulo');
assert(e.add(Infinity,NaN)===0&&e.add(1e308,0)===0,'i32 non-finite and large');
var converted=[];assert(e.add({valueOf:function(){converted.push('left');return 7}},{valueOf:function(){converted.push('right');return 8}})===15&&converted.join(',')==='left,right','coercion order and fallback');
console.log('reentry',e.reenter(8));
caught(RangeError,function(){e.reenter(100000)});assert(e.reenter(2)===2,'boundary depth recovers after overflow');
var buffer=e.memory.buffer,view=new Uint8Array(buffer);view[13]=91;assert(e.load(13)===91,'view aliases memory');e.store(14,117);assert(view[14]===117,'memory aliases view');
assert(buffer===e.memory.buffer,'buffer identity');
console.log('memory',buffer.byteLength,e.memory.grow(1),buffer.byteLength,view.byteLength,e.memory.buffer.byteLength);
var zero=e.memory.buffer;e.memory.grow(0);assert(zero.byteLength===0&&zero!==e.memory.buffer,'zero grow detaches');
var beforeWasmGrow=e.memory.buffer;assert(e.grow(1)===2,'Wasm grow succeeds');assert(beforeWasmGrow.byteLength===0,'Wasm growth detaches before JS resumes');
caught(RangeError,function(){e.memory.grow(1)});
assert(e.global.value===7,'initial global');e.global.value=45;assert(e.globalValue()===45&&e.global.valueOf()===45,'mutable global');
assert(e.table.length===1&&e.table.get(0)===e.add,'table function identity');e.table.set(0,e.alias);
console.log('global/table',e.global.value,e.indirect(5,6));
// Do not use WeakRef here: Ferroscript's current WeakRef conservatively keeps
// targets alive. After this closure, the Wasm global is the only live root.
(function(){var heldObject={answer:42};heldObject.self=heldObject;e.hold(heldObject);assert(e.held()===heldObject,'externref identity before collection')})();
e.collect();var object=e.held();assert(object.self===object&&object.answer===42,'externref global survives moving GC');
assert(e.local(object)===object,'externref local survives GC/reentry');
e.hold(null);assert(e.held()===null,'externref null');e.hold(undefined);assert(e.held()===undefined,'externref undefined');
console.log('externref',object.answer);
caught(WebAssembly.RuntimeError,function(){e.trap()});
var same=false;try{e.thrower()}catch(error){same=error===thrown&&error.stack===stack}assert(same,'JS exception identity and stack');
console.log('errors',same);
var order=[];var micro=Promise.resolve().then(function(){order.push('job')});e.add(1,2);order.push('sync');
micro.then(function(){console.log('jobs',order.join(','))});
