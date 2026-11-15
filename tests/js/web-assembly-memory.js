// Original binary assembly: sections, unsigned LEB128, and core opcodes.
function u(n){var a=[];do{var b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function str(s){var a=[];for(var i=0;i<s.length;i++)a.push(s.charCodeAt(i));return u(a.length).concat(a)}
function vec(a){var b=u(a.length);for(var i=0;i<a.length;i++)b=b.concat(a[i]);return b}
function sec(id,b){return [id].concat(u(b.length),b)}
function exp(n,k,i){return str(n).concat([k],u(i))}
function body(c){var b=[0].concat(c,[11]);return u(b.length).concat(b)}
function wasm(parts){var b=[0,97,115,109,1,0,0,0];for(var i=0;i<parts.length;i++)b=b.concat(parts[i]);return new Uint8Array(b)}
function assert(v,m){if(!v)throw new Error(m)}
function gcNow(){if(typeof JAWSM!=='undefined')JAWSM.collectGarbage();else if(typeof gc==='function')gc()}
var module=new WebAssembly.Module(wasm([
 sec(1,[1,96,1,127,1,127]),sec(3,[1,0]),
 sec(5,[1,1].concat(u(128),u(256))), // 8 MiB initially, maximum 16 MiB
 sec(6,[1,111,1,208,111,11]),
 sec(7,vec([exp('memory',2,0),exp('root',3,0),exp('load',0,0)])),
 sec(10,vec([body([32,0,45,0,0])]))
]));
var e=new WebAssembly.Instance(module).exports;
var old=e.memory.buffer,small=new Uint8Array(old,old.byteLength-16,16);
for(var i=0;i<16;i++)small[i]=i+10;
assert(e.load(8388608-1)===25,'large memory aliases small view');
// The graph has no remaining JavaScript root after this function returns.
(function(){var first={n:0},last=first;for(var i=1;i<12000;i++){last.next={n:i};last=last.next}last.next=first;e.root.value={first:first,last:last};})();
gcNow();gcNow();var root=e.root.value;
assert(root.last.n===11999&&root.last.next===root.first,'large externref graph survives GC');
var node=root.first,count=0;do{count++;node=node.next}while(node!==root.first);assert(count===12000,'all graph edges preserved');
assert(e.memory.grow(128)===128&&old.byteLength===0&&small.byteLength===0,'large growth detaches small view');
var current=new Uint8Array(e.memory.buffer);assert(current[8388608-1]===25&&current[16777215]===0,'growth preserves bytes and zeroes new memory');
console.log('large memory',current.byteLength,'graph',count);
// Distinct instances re-enter each other through JavaScript imports.
var bridge=new WebAssembly.Module(wasm([
 sec(1,[1,96,1,127,1,127]),sec(2,vec([str('env').concat(str('call'),[0,0])])),sec(3,[1,0]),
 sec(7,vec([exp('run',0,1)])),sec(10,vec([body([32,0,16,0])]))
]));
var a,b,sentinel={from:'import'},fail=false;
a=new WebAssembly.Instance(bridge,{env:{call:function(n){if(fail)throw sentinel;return n===0?0:b.run(n-1)+1}}}).exports;
b=new WebAssembly.Instance(bridge,{env:{call:function(n){return n===0?0:a.run(n-1)+1}}}).exports;
assert(a.run(12)===12&&b.run(11)===11,'cross-instance re-entry');
fail=true;var same=false;try{b.run(3)}catch(x){same=x===sentinel}assert(same,'cross-instance exception identity');
fail=false;assert(a.run(2)===2,'cross-instance recovery');
console.log('cross-instance calls and exceptions');
