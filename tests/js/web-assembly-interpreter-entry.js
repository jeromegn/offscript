// Original binary encoder: a single exported add, identity, or unreachable
// body. Reproduce each module by running this file; no assembler is required.
function u(n){const a=[];do{const b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function sec(k,b){return [k].concat(u(b.length),b)}
function make(p,r,c){const body=[0].concat(c,[11]);return new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0].concat(sec(1,[1,96,p.length].concat(p,[r.length],r)),sec(3,[1,0]),sec(7,[1,1,102,0,0]),sec(10,[1].concat(u(body.length),body)))))).exports.f}
function check(x,m){if(!x)throw Error(m)}
const add=make([127,127],[127],[32,0,32,1,106]),id=make([124],[124],[32,0]),ref=make([111],[111],[32,0]);
let f=add;function call(a,b){return f(a,b)}
for(let i=0;i<4000;i++)check(call(i,1)===i+1,'integer call');
for(const n of [-2147483648,-536870913,-536870912,-1,0,536870911,536870912,2147483647])check(call(n,0)===n,'signed boxing '+n);
check(call(2147483647,1)===-2147483648,'wrapped result');
let order='';const a={valueOf(){order+='a';check(call(3,4)===7,'coercion reentry');if(typeof JAWSM!=='undefined')JAWSM.collectGarbage();return 9}},b={valueOf(){order+='b';return 2}};
check(call(a,b)===11&&order==='ab','coercion order and roots');
for(let i=0;i<20;i++){let error;try{call(Symbol(),0)}catch(e){error=e}check(error instanceof TypeError&&call(4,5)===9,'budget after coercion throw')}
f=id;for(const n of [-0,0,NaN,Infinity,-Infinity,0.25,2147483648])check(Object.is(call(n),n),'f64 bits');
f=ref;const object={identity:1};check(call(object)===object&&call(null)===null&&call(undefined)===undefined,'reference identity');
f=function(a,b){return a*b};check(call(6,7)===42,'replacement guard');
f=make([127,127],[127],[0]);for(let i=0;i<20;i++){let error;try{call(0,0)}catch(e){error=e}check(error instanceof WebAssembly.RuntimeError,'trap classification')}
f=add;check(call(20,22)===42,'budget after trap');
console.log('Wasm interpreter entries true');
