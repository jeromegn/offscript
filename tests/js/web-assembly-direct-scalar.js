// Original minimal encoder; every body below is reproducible from Wasm opcodes.
function u(n){const r=[];do{const b=n&127;n>>>=7;r.push(b|(n?128:0))}while(n);return r}
function section(id,b){return [id,...u(b.length),...b]}
function fn(params,results,ops){const body=[0,...ops,11];return new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array([
  0,97,115,109,1,0,0,0,...section(1,[1,96,params.length,...params,results.length,...results]),
  ...section(3,[1,0]),...section(7,[1,1,102,0,0]),...section(10,[1,...u(body.length),...body])
]))).exports.f}
function check(v){if(!v)throw Error('direct Wasm scalar')}
const add=fn([127,127],[127],[32,0,32,1,106]);
const subtract=fn([127,127],[127],[32,0,32,1,107]);
let numeric=add;
function numbers(n){let total=0;for(let i=0;i<n;i++)total+=numeric(i&1023,1);return total}
for(let n=0;n<100;n++)check(numbers(1024)===524800);
numeric=subtract;check(numbers(1024)===522752);
numeric=(a,b)=>a*b;check(numbers(1024)===523776);
numeric=new Proxy(add,{apply(f,t,a){return f(...a)+1}});check(numbers(1024)===525824);
numeric=add;check(add(2**64,NaN)===0&&add(-(2**64),Infinity)===0);
const identity=fn([111],[111],[32,0]);let reference=identity;
function refs(x,n){let result;for(let i=0;i<n;i++)result=reference(x);return result}
const object={answer:42};for(let i=0;i<100;i++)check(refs(object,1000)===object);
for(const v of [undefined,null,object,1.25,-0,1n,Symbol('x'),'text'])check(Object.is(refs(v,10),v));
reference=x=>({wrapped:x});check(refs(object,2).wrapped===object);
reference=identity.bind(null);check(refs(object,2)===object);
reference=new Proxy(identity,{apply(f,t,a){return f(a[0])}});check(refs(object,2)===object);
reference=0;try{refs(object,2);check(false)}catch(e){check(e instanceof TypeError)}
let nothing=fn([],[],[]);
function voids(n){let value;for(let i=0;i<n;i++)value=nothing();return value}
for(let i=0;i<100;i++)check(voids(1000)===undefined);
nothing=()=>42;check(voids(1)===42);
nothing=fn([],[],[0]);
for(let i=0;i<1200;i++){try{voids(1);check(false)}catch(e){check(e instanceof WebAssembly.RuntimeError)}}
function caughtTraps(n){let seen=0;for(let i=0;i<n;i++){try{nothing()}catch(e){if(e instanceof WebAssembly.RuntimeError)seen++}}return seen}
check(caughtTraps(1500)===1500);
nothing=fn([],[],[]);check(voids(1)===undefined);
console.log('Wasm direct scalar guards true');
