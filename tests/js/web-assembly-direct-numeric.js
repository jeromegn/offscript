// Direct calls of i32 -> i32 and (f64, f64) -> f64 exports, and of numeric
// exports with boxed operands or results. Original opcode encodings.
function u(n){const r=[];do{const b=n&127;n>>>=7;r.push(b|(n?128:0))}while(n);return r}
function section(id,b){return [id,...u(b.length),...b]}
function fn(params,results,ops,imports){
  const types=[1,96,params.length,...params,results.length,...results],body=[0,...ops,11];
  return new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array([
    0,97,115,109,1,0,0,0,...section(1,types),...(imports?section(2,[1,1,101,1,102,0,0]):[]),
    ...section(3,[1,0]),...section(7,[1,1,102,0,imports?1:0]),...section(10,[1,...u(body.length),...body])
  ])),imports).exports.f}
function check(v,text){if(!v)throw Error('direct Wasm numeric: '+text)}
const I=127,D=124;
const inc=fn([I],[I],[32,0,65,1,106]),neg=fn([I],[I],[65,0,32,0,107]);
const mul=fn([D,D],[D],[32,0,32,1,162]),sub=fn([D,D],[D],[32,0,32,1,161]);
const add=fn([I,I],[I],[32,0,32,1,106]),twice=fn([D],[D],[32,0,32,0,160]);

let unary=inc,binary=mul;
function ints(n){let t=0;for(let i=0;i<n;i++)t+=unary(i);return t}
function doubles(n){let t=0;for(let i=0;i<n;i++)t+=binary(i+0.5,2);return t}
function boxed1(f,x){return f(x)}
function boxed2(f,x,y){return f(x,y)}
for(let w=0;w<100;w++){
  check(ints(1000)===500500,'ints');check(doubles(1000)===1000000,'doubles');
  for(let i=0;i<20;i++){check(boxed1(unary,i)===i+1,'boxed i32');check(boxed2(binary,i,0.5)===i/2,'boxed f64')}
}
// One site, every numeric signature, and bits that boxing must not lose.
for(let i=0;i<50;i++){
  check(boxed1(twice,1.25)===2.5&&boxed1(neg,7)===-7&&boxed2(add,2,3)===5&&boxed2(sub,2,3.5)===-1.5,'signatures');
  check(Object.is(boxed2(mul,-0,1),-0)&&Object.is(boxed1(neg,-0),0),'negative zero');
  check(Number.isNaN(boxed2(mul,NaN,1))&&boxed2(mul,Infinity,-2)===-Infinity,'non-finite');
  check(boxed1(inc,4294967296.75)===1&&boxed1(inc,2147483647)===-2147483648&&boxed1(inc,NaN)===1&&boxed1(inc,-1e300)===1,'ToInt32');
}
// Coercions, their order and their errors, once each.
let order='';
const value=(name,v)=>({valueOf(){order+=name;return v}});
check(boxed2(mul,value('a',3),value('b',4))===12&&boxed1(inc,value('c',5))===6&&order==='abc','coercion '+order);
check(boxed1(inc,'41')===42&&boxed1(inc,true)===2&&boxed1(inc,null)===1&&boxed1(inc,undefined)===1,'primitives');
check(boxed2(mul,'3','4')===12&&Number.isNaN(boxed2(mul,undefined,1)),'strings');
for(const bad of [1n,Symbol()])for(const f of [()=>boxed1(inc,bad),()=>boxed2(mul,1,bad)]){
  let threw=false;try{f()}catch(e){threw=e instanceof TypeError}check(threw,'TypeError')}
const sentinel=Error('valueOf');
try{boxed2(mul,1,{valueOf(){throw sentinel}});check(false,'throw')}catch(e){check(e===sentinel,'identity')}
check(inc()===1&&inc(1,2)===2&&Number.isNaN(mul(1))&&mul(2,3,4)===6,'arity');
// Rebinding to another export, a JS function, a proxy and a non-function.
unary=neg;check(ints(10)===-45,'rebound export');
unary=x=>x*2;check(ints(10)===90,'rebound function');
unary=inc.bind(null);check(ints(10)===55,'bound');
unary=new Proxy(inc,{apply(f,t,a){return f(...a)+1}});check(ints(10)===65,'proxy');
unary=0;try{ints(1);check(false,'call')}catch(e){check(e instanceof TypeError,'not callable')}
binary=sub;check(doubles(10)===30,'rebound f64');
binary=(a,b)=>a+'|'+b;check(boxed2(binary,1,2)==='1|2','string result');
// Traps, thrown JS values and recursion through JS keep the call budget.
const trapI=fn([I],[I],[0]),trapD=fn([D,D],[D],[0]);let traps=0;
for(let i=0;i<1500;i++){
  try{boxed1(trapI,i)}catch(e){if(e instanceof WebAssembly.RuntimeError)traps++}
  try{boxed2(trapD,i,i)}catch(e){if(e instanceof WebAssembly.RuntimeError)traps++}
}
check(traps===3000,'traps');
const thrower=fn([I],[I],[32,0,16,0],{e:{f(){throw sentinel}}});
for(let i=0;i<100;i++)try{boxed1(thrower,i);check(false,'import')}catch(e){check(e===sentinel,'import identity')}
const down=fn([I],[I],[32,0,16,0],{e:{f(n){return n===0?7:boxed1(down,n-1)}}});
check(boxed1(down,20)===7,'recursion');
// Function objects keep their identity, reflection and [[Call]]-only nature.
check(inc.name==='0'&&inc.length===1&&mul.length===2&&/native code/.test(String(inc)),'reflection');
try{new inc(1);check(false,'construct')}catch(e){check(e instanceof TypeError,'constructor')}
check(inc.call(null,1)===2&&mul.apply(null,[2,3])===6&&[1,2].map(x=>inc(x)).join()==='2,3','indirect');
console.log('Wasm direct numeric signatures true');
