// Original opcode encoder. Tier-up observes one native signature, then the
// binding changes: the guard must use the live function and its capture slot.
function u(n){const a=[];do{const b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function sec(i,b){return [i].concat(u(b.length),b)}
function make(op){return new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array(
 [0,97,115,109,1,0,0,0].concat(sec(1,[1,96,2,127,127,1,127]),sec(3,[1,0]),
 sec(7,[1,1,102,0,0]),sec(10,[1,7,0,32,0,32,1,op,11]))))).exports.f}
function check(v){if(!v)throw Error('Wasm call guard')}
let f=make(106);
function call(a,b){return f(a,b)}
for(let w=0;w<200;w++)for(let i=0;i<1000;i++)check(call(i,1)===i+1);
const add=f;f=make(107);check(call(9,2)===7);
f=function(a,b){return a*b};check(call(9,2)===18);
f=new Proxy(add,{apply(target,receiver,args){return target(...args)+100}});check(call(9,2)===111);
f=add;let order='';check(call({valueOf(){order+='a';return 3}},{valueOf(){order+='b';return 4}})===7&&order==='ab');
check(call(4294967297,-4294967298)===-1&&call(NaN,Infinity)===0);
check(call(2.75,-3.25)===-1&&call(2147483647,1)===-2147483648);
console.log('Wasm call guards true');
