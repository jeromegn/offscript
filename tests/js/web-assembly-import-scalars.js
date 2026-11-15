// Original Wasm encoder: two identical signatures, an imported callback and a
// forwarding export. These are plain section/opcode bytes, not tool output.
function u(n){const a=[];do{const b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function sec(k,b){return [k].concat(u(b.length),b)}
function forward(parameters,results,callback){
 const p=parameters,r=results,code=[0];for(let i=0;i<p.length;i++)code.push(32,i);code.push(16,0,11);
 const binary=[0,97,115,109,1,0,0,0].concat(sec(1,[1,96,p.length].concat(p,[r.length],r)),sec(2,[1,1,101,1,102,0,0]),sec(3,[1,0]),sec(7,[1,1,102,0,1]),sec(10,[1].concat(u(code.length),code)));
 return new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array(binary)),{e:{f:callback}}).exports.f;
}
function check(v,m){if(!v)throw Error(m)}
function sum(a,b){return a+b}
function double(a){return a+0.25}
function identity(a){return a}
let calls=0;function nothing(){calls++}
const ii=forward([127,127],[127],sum),dd=forward([124],[124],double),rr=forward([111],[111],identity),vv=forward([],[],nothing);
const object={value:7};for(let i=0;i<20000;i++){check(ii(i,3)===i+3,'integer scalar');check(dd(i)===i+0.25,'double scalar');check(rr(object)===object,'reference scalar');vv()}
check(calls===20000,'void calls');
for(const value of [undefined,null,false,true,0,13.25,-0,NaN,42n,'identity',Symbol('reference')])check(Object.is(rr(value),value),'primitive reference identity');
function collect(value){if(typeof JAWSM!=='undefined')JAWSM.collectGarbage();return value}
check(forward([111],[111],collect)(object)===object,'reference lives across callback GC');check(rr(null)===null&&rr(undefined)===undefined,'null/undefined conversion');
check(Object.is(dd(-0.25),0)&&Number.isNaN(dd(NaN))&&dd(Infinity)===Infinity,'double special');
function capture(n){return function callback(a,b){return a+b+n}}
const captured=forward([127,127],[127],capture(5));check(captured(2,3)===10,'captured scope');
function missing(a,b,c){return a+b+c}
check(forward([127,127],[127],missing)(2,3)===0,'missing argument stays undefined');
function args(a,b){return arguments.length+arguments[0]+arguments[1]}
check(forward([127,127],[127],args)(2,3)===7,'arguments fallback');
function defaulted(a,b=5){return a+b}
check(forward([124],[124],defaulted)(2)===7,'defaulted fallback');
const receiver=forward([], [127],function(){return this===undefined?1:2});check(receiver()===2,'sloppy receiver');
const strictReceiver=forward([], [127],function(){'use strict';return this===undefined?1:2});check(strictReceiver()===1,'strict receiver');
let converts=0;function result(a,b){return {valueOf(){converts++;return a+b+4294967296}}}
check(forward([127,127],[127],result)(2,3)===5&&converts===1,'object result converted once');
function infinity(a,b){return Infinity}function large(a,b){return 4294967297.75}
check(forward([127,127],[127],infinity)(1,2)===0&&forward([127,127],[127],large)(1,2)===1,'ToInt32 result');
const thrown={identity:'throw'};function fail(a,b){throw thrown}
const failing=forward([127,127],[127],fail);for(let i=0;i<20;i++){let caught;try{failing(1,2)}catch(e){caught=e}check(caught===thrown,'exception identity');check(ii(4,5)===9,'call budget restored')}
let nested;function recurse(a,b){return a===0?b:nested(a-1,b+1)}nested=forward([127,127],[127],recurse);check(nested(20,1)===21,'reentrant import');
function wide(a,b){return 1n}let typeError=false;try{forward([127,127],[127],wide)(1,2)}catch(e){typeError=e instanceof TypeError}check(typeError,'BigInt numeric result');
function undef(a,b){}function nil(a,b){return null}function boolean(a,b){return true}
check(forward([127,127],[127],undef)(1,2)===0&&forward([127,127],[127],nil)(1,2)===0&&forward([127,127],[127],boolean)(1,2)===1,'primitive result conversion');
function stackCallback(a,b){if(a+b>0)throw Error('import stack');return 0}
let stack;try{forward([127,127],[127],stackCallback)(1,2)}catch(e){stack=e.stack}check(typeof stack==='string'&&stack.includes('stackCallback'),'callback stack retained');
let ticks=0;function schedule(a,b){queueMicrotask(function(){ticks++});return a+b}
const queued=forward([127,127],[127],schedule);for(let i=0;i<3;i++)check(queued(1,2)===3,'queued callback result');check(ticks===0,'no checkpoint in import');Promise.resolve().then(function(){check(ticks===3,'callbacks drain after outer turn')});
console.log('Wasm import scalar guards true');
