// Original encodings: values are read before type matching. A later getter
// wins over an invalid earlier import, matching Node and the JS interface.
function u(n){let a=[];do{let b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function s(x){return u(x.length).concat(Array.from(x,c=>c.charCodeAt(0)))}
function section(i,p){return [i].concat(u(p.length),p)}
function module(first){return new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0].concat(section(1,[1,96,0,0]),section(2,[2].concat(s('e'),s('first'),first,s('e'),s('next'),[0,0])))))}
function check(value,message){if(!value)throw Error(message)}
function invalid(first,value){let read=false;const sentinel={};const e={first:value,get next(){read=true;throw sentinel}};let ok=false;try{new WebAssembly.Instance(module(first),{e})}catch(e){ok=e===sentinel}check(ok&&read,'getters precede type matching')}
invalid([2,1,0,1],new WebAssembly.Memory({initial:0,maximum:2}));
invalid([1,112,1,0,1],new WebAssembly.Table({element:'anyfunc',initial:0,maximum:2}));
let converted=false;invalid([3,127,0],{valueOf(){converted=true;return 1}});check(!converted,'global import is not coerced');
invalid([4,0,0],new WebAssembly.Tag({parameters:['i32']}));
const fn=new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0,1,6,1,96,1,127,1,127,3,2,1,0,7,5,1,1,102,0,0,10,6,1,4,0,32,0,11]))).exports.f;
invalid([0,0],fn);invalid([0,0],undefined);invalid([2,1,0,1],{});
let called=0;const proxy=new Proxy(function(){called++},{});
new WebAssembly.Instance(module([0,0]),{e:{first:proxy,next:proxy}});check(called===0,'callable proxy accepted without invocation');
console.log('import validation order true');
