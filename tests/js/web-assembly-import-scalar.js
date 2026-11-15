// Original encoding: export f(a,b), which calls the imported e.f(a,b).
function sec(k,b){return [k,b.length].concat(b)}
const bytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(
 sec(1,[1,96,2,127,127,1,127]),sec(2,[1,1,101,1,102,0,0]),
 sec(3,[1,0]),sec(7,[1,1,102,0,1]),sec(10,[1,8,0,32,0,32,1,16,0,11])));
const module_=new WebAssembly.Module(bytes);
function wasm(f){return new WebAssembly.Instance(module_,{e:{f}}).exports.f}
function check(v){if(!v)throw Error('scalar import')}
function plain(a,b){return a+b}
const add=wasm(plain);for(let n=0;n<20000;n++)check(add(n,1)===n+1);
function sloppy(a,b){return this===globalThis?a+b:-999}
function strict(a,b){'use strict';return this===undefined?a+b:-999}
check(wasm(sloppy)(2,3)===5&&wasm(strict)(2,3)===5);
const lexical=this;check(wasm((a,b)=>this===lexical?a+b:-999)(4,5)===9);
const receiver={};check(wasm(function(a,b){return this===receiver?a+b:-999}.bind(receiver))(6,7)===13);
let calls=0;
const proxy=new Proxy(plain,{apply(f,self,args){calls++;check(self===undefined);return Reflect.apply(f,self,args)}});
check(wasm(proxy)(8,9)===17&&calls===1);
let conversions=0;const object={valueOf(){conversions++;return 42}};
check(wasm(function(){return object})(0,0)===42&&conversions===1);
const sentinel=new Error('same exception'),stack=sentinel.stack;
const fail=wasm(function(){throw sentinel});
try{fail(0,0);check(false)}catch(e){check(e===sentinel&&e.stack===stack)}
check(add(10,11)===21);
console.log('scalar import true');
