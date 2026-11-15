// Original ULEB/opcode encodings from benchmarks/web-assembly/call-matrix.py.
function check(x){if(!x)throw Error("typed Wasm entry")}
function load(b){return new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array(b))).exports}
const double=load([0, 97, 115, 109, 1, 0, 0, 0, 1, 6, 1, 96, 1, 124, 1, 124, 3, 2, 1, 0, 7, 5, 1, 1, 102, 0, 0, 10, 16, 1, 14, 0, 32, 0, 68, 0, 0, 0, 0, 0, 0, 224, 63, 160, 11]);
const empty=load([0, 97, 115, 109, 1, 0, 0, 0, 1, 4, 1, 96, 0, 0, 3, 2, 1, 0, 6, 6, 1, 127, 1, 65, 0, 11, 7, 9, 2, 1, 102, 0, 0, 1, 103, 3, 0, 10, 11, 1, 9, 0, 35, 0, 65, 1, 106, 36, 0, 11]);
const reference=load([0, 97, 115, 109, 1, 0, 0, 0, 1, 6, 1, 96, 1, 111, 1, 111, 3, 2, 1, 0, 7, 5, 1, 1, 102, 0, 0, 10, 6, 1, 4, 0, 32, 0, 11]);
for(let n=0;n<20000;n++){check(double.f(n+0.25)===n+0.75);empty.f();}
check(empty.g.value===20000&&empty.f(1,Symbol())===undefined);
check(double.f({valueOf(){return 1.25}})===1.75);
check(Number.isNaN(double.f(undefined))&&double.f(Infinity)===Infinity);
for(const bad of [Symbol(),1n]){let threw=false;try{double.f(bad)}catch(e){threw=e instanceof TypeError}check(threw)}
for(const value of [undefined,null,0,-0,NaN,1.25,17n,Symbol('x'),'text',{},()=>{}]){
 for(let n=0;n<100;n++)check(Object.is(reference.f(value),value));
}
let constructor=false;try{new double.f(1)}catch(e){constructor=e instanceof TypeError}check(constructor);
check(Function.prototype.toString.call(double.f).includes('[native code]'));
console.log('typed Wasm entries true');
