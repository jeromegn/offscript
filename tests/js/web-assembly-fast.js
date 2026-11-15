// Original opcode encoder: forward two i32 arguments to a JavaScript import.
function u(n){const a=[];do{const b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function sec(i,b){return [i].concat(u(b.length),b)}
function str(s){return u(s.length).concat(Array.from(s,c=>c.charCodeAt(0)))}
const bytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(
 sec(1,[1,96,2,127,127,1,127]),sec(2,[1].concat(str('e'),str('f'),[0,0])),
 sec(3,[1,0]),sec(7,[1].concat(str('f'),[0,1])),sec(10,[1,8,0,32,0,32,1,16,0,11])));
let f, calls=0,recurse=false;
const sentinel=new Error('import sentinel'), stack=sentinel.stack;
f=new WebAssembly.Instance(new WebAssembly.Module(bytes),{e:{f(a,b){
 calls++;
 if(a===-1)throw sentinel;
 if(recurse && a>100)return f(a-1,b)+0;
 return a+b;
}}}).exports.f;
function assert(v){if(!v)throw new Error('fast boundary assertion')}
assert(f(2,3)===5 && f.call(Symbol(),4,5)===9 && f.apply(null,[6,7])===13);
assert(f.bind({},8)(9)===17 && new Proxy(f,{})(10,11)===21);
let order='';
assert(f({valueOf(){order+='a';return 12}},{valueOf(){order+='b';return 13}})===25 && order==='ab');
assert(f(true,false)===1 && f(500000000,500000000)+1===1000000001);
assert(f(2.75,3.25)===5 && f()===0 && f(14,15,Symbol())===29);
assert(f(2147483647,1)===-2147483648);
assert(f(NaN,Infinity)===0 && f(4294967297,-4294967298)===-1);
assert(f(2.75,1)===3 && f(1,-2.75)===-1 && Object.is(f(-0,0),0));
try{f(-1.5,0);assert(false)}catch(e){assert(e===sentinel && e.stack===stack)}
try{const trapped=f(-1,0)+1;assert(false)}catch(e){assert(e===sentinel && e.stack===stack)}
let overflow=false;recurse=true;try{f(10000,0)}catch(e){overflow=e instanceof RangeError}recurse=false;assert(overflow);
assert(f(16,17)===33);
// Indirect eval used as a coercion hook must see global bindings, without
// interpreting the native function's opaque capture scope as lexical slots.
globalThis.number=41;const indirect={};
// Whole-program regressions omit the dynamic compiler; linked CLI/Node runs
// additionally probe eval as the coercion hook, through the native twin scope.
indirect[Symbol.toPrimitive]=typeof globalThis.eval==='function'?globalThis.eval:function(){return globalThis.number};
assert(f(indirect,1)===42);delete globalThis.number;
// A public property cannot forge the engine's private native-entry marker.
function ordinary(a,b){return a+b+100}ordinary.source=-1;
assert(ordinary(1,2)===103 && Function.prototype.toString.call(f).includes('[native code]'));
console.log('fast boundary',true,overflow,order);
