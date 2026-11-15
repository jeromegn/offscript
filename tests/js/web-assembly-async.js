// Original section/opcode encoders; no external assembler or suite sources.
function u(n){const a=[];do{const b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function sec(i,b){return [i].concat(u(b.length),b)}
function str(s){return u(s.length).concat(Array.from(s,c=>c.charCodeAt(0)))}
const header=[0,97,115,109,1,0,0,0];
const bytes=new Uint8Array(header.concat(sec(1,[1,96,2,127,127,1,127]),sec(3,[1,0]),sec(7,[1].concat(str('add'),[0,0])),sec(10,[1,7,0,32,0,32,1,106,11])));
const forward=new Uint8Array(header.concat(sec(1,[1,96,2,127,127,1,127]),sec(2,[1].concat(str('e'),str('f'),[0,0])),sec(3,[1,0]),sec(7,[1].concat(str('add'),[0,1])),sec(10,[1,8,0,32,0,32,1,16,0,11])));
function check(v){if(!v)throw new Error('async assertion')}
async function rejected(p,C,value){check(p instanceof Promise);let hit=false;try{await p}catch(e){hit=value?e===value:e instanceof C}check(hit)}
function large(){
 const count=4096,repeat=82,c=new Uint8Array(2+3*repeat);c.set([32,0]);for(let i=0;i<repeat;i++)c.set([65,1,106],2+3*i);
 const body=new Uint8Array(u(c.length+2).concat([0],Array.from(c),[11]));const head=u(count),code=new Uint8Array(head.length+count*body.length);code.set(head);for(let i=0;i<count;i++)code.set(body,head.length+i*body.length);
 const funcs=new Uint8Array(head.length+count);funcs.set(head);
 const parts=[new Uint8Array(header),new Uint8Array(sec(1,[1,96,1,127,1,127])),new Uint8Array([3].concat(u(funcs.length))),funcs,new Uint8Array([10].concat(u(code.length))),code];
 let length=0;for(const part of parts)length+=part.length;const out=new Uint8Array(length);let at=0;for(const part of parts){out.set(part,at);at+=part.length}return out;
}
(async function(){
 await rejected(WebAssembly.compile(),TypeError);await rejected(WebAssembly.compile(7),TypeError);await rejected(WebAssembly.compile(new Uint8Array([1])),WebAssembly.CompileError);
 const copy=bytes.slice(),pending=WebAssembly.compile(copy);check(pending instanceof Promise);copy.fill(255);
 if(typeof JAWSM!=='undefined')JAWSM.collectGarbage();
 const module=await pending;check(module instanceof WebAssembly.Module && WebAssembly.Module.exports(module)[0].name==='add');
 const instance=await WebAssembly.instantiate(module);check(instance instanceof WebAssembly.Instance && instance.exports.add(20,22)===42);
 const pair=await WebAssembly.instantiate(bytes);check(pair.module instanceof WebAssembly.Module && pair.instance instanceof WebAssembly.Instance && pair.instance.exports.add(1,2)===3);
 const imported=new WebAssembly.Module(forward);let gets=0;const object={answer:61};
 const linked=WebAssembly.instantiate(imported,{e:{get f(){gets++;return ()=>object.answer}}});
 // Node's observable timing is recorded rather than inferred from promises.
 const synchronous=gets; if(typeof JAWSM!=='undefined')JAWSM.collectGarbage();
 check((await linked).exports.add(0,0)===61 && gets===1);
 console.log('async imports',synchronous,gets);
 await rejected(WebAssembly.instantiate(imported,{e:{}}),WebAssembly.LinkError);
 await rejected(WebAssembly.instantiate(7),TypeError);
 const startBytes=new Uint8Array(header.concat(sec(1,[1,96,0,0]),sec(2,[1].concat(str('e'),str('f'),[0,0])),sec(8,[0])));
 let started=false;const ordering=[];
 const startedPromise=WebAssembly.instantiate(new WebAssembly.Module(startBytes),{e:{f(){started=true}}});check(started);
 startedPromise.then(()=>ordering.push('instance'));queueMicrotask(()=>ordering.push('micro'));await Promise.resolve();check(ordering.join(',')==='instance,micro');
 const sentinel=new Error('start sentinel'),stack=sentinel.stack;
 await rejected(WebAssembly.instantiate(new WebAssembly.Module(startBytes),{e:{f(){throw sentinel}}}),null,sentinel);check(sentinel.stack===stack);
 // Compiling runs off the owner thread: a timer gets a turn while the large
 // author module is compiling. Node's timer/compile race is not standardized.
 let ticks=0;const slow=WebAssembly.compile(large());setTimeout(()=>ticks++,0);await slow;
 if(typeof JAWSM!=='undefined')check(ticks>0);
 await new Promise(resolve=>setTimeout(resolve,0));check(ticks===1);
 // Rejected requests and consumed tickets release admission immediately,
 // without waiting for a collector cycle.
 for(let i=0;i<96;i++)await rejected(WebAssembly.compile(7),TypeError);
 for(let i=0;i<20;i++)check((await WebAssembly.compile(bytes)) instanceof WebAssembly.Module);
 const batch=[];for(let i=0;i<8;i++)batch.push(WebAssembly.compile(bytes));check((await Promise.all(batch)).length===8);
 const oldPromise=globalThis.Promise,oldTimeout=globalThis.setTimeout;let primordial;
 try{globalThis.Promise=function(){throw Error('poisoned Promise')};globalThis.setTimeout=function(){throw Error('poisoned timer')};primordial=WebAssembly.compile(bytes)}finally{globalThis.Promise=oldPromise;globalThis.setTimeout=oldTimeout}
 check(primordial instanceof Promise && (await primordial) instanceof WebAssembly.Module);
 check(Function.prototype.toString.call(WebAssembly.compile).includes('[native code]'));
 console.log('async API',true,ticks);
})().catch(error=>{console.log('async failure',error&&error.name,error&&error.message);throw error});
