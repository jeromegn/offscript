// Original binary encoder: all function bodies below are written as opcodes.
function u(n){var a=[];do{var b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function join(parts){var n=0;for(var i=0;i<parts.length;i++)n+=parts[i].length;var b=new Uint8Array(n),at=0;for(var i=0;i<parts.length;i++){b.set(parts[i],at);at+=parts[i].length}return b}
function sec(id,b){return join([[id],u(b.length),b])}
function str(s){var b=[];for(var i=0;i<s.length;i++)b.push(s.charCodeAt(i));return u(b.length).concat(b)}
function exp(s,k,n){return str(s).concat([k],u(n))}
function body(c){var b=[0].concat(c,[11]);return u(b.length).concat(b)}
function bytes(){
 var names=['add','unreachable','divide','oob','indirect','recurse','growTrap','callback','growThrow'];
 var bodies=[body([32,0,32,1,106]),body([0]),body([32,0,32,1,109]),body([32,0,40,2,0]),body([32,0,32,1,65,0,17,0,0]),body([32,0,32,1,16,6]),body([65,1,64,0,26,0]),body([32,0,32,1,16,0]),body([65,1,64,0,26,32,0,32,1,16,0])];
 var exports=[u(names.length+1)];for(var i=0;i<names.length;i++)exports.push(exp(names[i],0,i+1));exports.push(exp('memory',2,0));
 return join([[0,97,115,109,1,0,0,0],sec(1,[1,96,2,127,127,1,127]),sec(2,[1].concat(str('env'),str('callback'),[0,0])),sec(3,[9,0,0,0,0,0,0,0,0,0]),sec(4,[1,112,1,1,1]),sec(5,[1,1,1,2]),sec(7,join(exports)),sec(10,join([[9]].concat(bodies)))]);
}
function assert(x){if(!x)throw new Error('typed WebAssembly boundary assertion')}
var e,seen=0,thrown=new Error('sentinel'),stack=thrown.stack;
var module=new WebAssembly.Module(bytes());
e=new WebAssembly.Instance(module,{env:{callback:function(a,b){
 if(a===7){try{e.divide(1,0)}catch(x){assert(x instanceof WebAssembly.RuntimeError);seen++}return a+b}
 if(a===8){assert(old.byteLength===0);throw thrown}
 throw thrown;
}}}).exports;
assert(e.add({valueOf:function(){return 4294967297}},2)===3);
assert(e.add(undefined,undefined)===0);
assert(e.callback(7,4)===11&&seen===1);
for(var i=0;i<4;i++){
 var f=[e.unreachable,e.divide,e.oob,e.indirect][i];
 try{f(-1,0);assert(false)}catch(x){assert(x instanceof WebAssembly.RuntimeError)}
}
try{e.recurse(0,0);assert(false)}catch(x){assert(x instanceof RangeError)}
try{e.callback(1,2);assert(false)}catch(x){assert(x===thrown&&x.stack===stack)}
var old=e.memory.buffer;
try{e.growThrow(8,0);assert(false)}catch(x){assert(x===thrown&&x.stack===stack)}
assert(old.byteLength===0&&e.memory.buffer.byteLength===131072);
var other=new WebAssembly.Instance(module,{env:{callback:function(){return 0}}}).exports;
old=other.memory.buffer;
try{other.growTrap(1,0);assert(false)}catch(x){assert(x instanceof WebAssembly.RuntimeError)}
assert(old.byteLength===0&&other.memory.buffer.byteLength===131072);
assert(e.add(20,22)===42);
console.log('typed boundary',seen,old.byteLength,e.add.length,e.add.name);
