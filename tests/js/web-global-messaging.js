function check(x){if(!x)throw Error('web messaging')}
function throws(name,f){let yes=false;try{f()}catch(e){yes=e.name===name}check(yes)}
const offscript=typeof JAWSM==='object';
const c0=new MessageChannel();
check(c0.port1 instanceof MessagePort && c0.port2 instanceof EventTarget && c0.port1!==c0.port2);
throws('TypeError',()=>new MessagePort());throws('TypeError',()=>MessageChannel());
throws('TypeError',()=>MessagePort.prototype.postMessage.call({},1));
const me=new MessageEvent('x',{data:{x:1},origin:'\ud800',lastEventId:7,source:c0.port1,ports:[c0.port2],cancelable:true});
check(me instanceof Event && me.data.x===1 && me.origin==='\ufffd' && me.lastEventId==='7' && me.source===c0.port1);
check(me.ports.length===1 && me.ports[0]===c0.port2 && Object.isFrozen(me.ports) && me.ports===me.ports);
me.initEvent('new');check(me.data.x===1 && me.ports[0]===c0.port2);
me.initMessageEvent('again',true,true,42,'origin','id',null,[]);
if(offscript)check(me.type==='again'&&me.bubbles&&me.cancelable&&me.data===42&&me.origin==='origin'&&me.lastEventId==='id'&&me.source===null&&me.ports.length===0);
throws('TypeError',()=>new MessageEvent('x',{ports:[{}]}));
let iteratorClosed=0;
function invalidSequence(){return {[Symbol.iterator](){let once=false;return {next(){if(once)return {done:true};once=true;return {value:1,done:false}},return(){iteratorClosed++;throw Error('close')}}}}}
if(offscript){
 throws('TypeError',()=>c0.port1.postMessage(1,invalidSequence()));
 throws('TypeError',()=>new MessageEvent('x',{ports:invalidSequence()}));
 check(iteratorClosed===2);
}

class Channel extends MessageChannel{};const subclass=new Channel();check(subclass instanceof Channel);subclass.port1.close();subclass.port2.close();
if(offscript){
 for(const fn of [MessageChannel,MessagePort,MessageEvent,c0.port1.postMessage,c0.port1.start,c0.port1.close,me.initMessageEvent,Object.getOwnPropertyDescriptor(MessageEvent.prototype,'data').get])check(Function.prototype.toString.call(fn).includes('[native code]'));
}
c0.port1.close();c0.port2.close();
console.log('messaging constructors ok');
async function main(){
 const c=new MessageChannel();const values=[];const original={x:1};
 let resolveFirst;const firstDone=new Promise(r=>resolveFirst=r);
 c.port1.addEventListener('message',function(e){
  check(this===c.port1&&e.target===c.port1&&e instanceof MessageEvent);
  check(e.origin===''&&e.lastEventId===''&&e.source===null&&e.ports.length===0&&Object.isFrozen(e.ports));
  if(offscript)check(e.isTrusted);
  if(e.data.x===1){values.push('first');queueMicrotask(()=>values.push('micro'))}
  else{check(e.data===2&&values.join()==='first,micro');resolveFirst()}
 });
 c.port2.postMessage(original);original.x=9;
 queueMicrotask(()=>{check(values.length===0);c.port1.start();c.port2.postMessage(2)});
 await firstDone;c.port1.close();c.port2.close();
 const automatic=new MessageChannel();automatic.port2.postMessage(3);
 await new Promise(resolve=>{automatic.port1.onmessage=e=>{check(e.data===3);resolve()}});
 automatic.port1.close();automatic.port2.close();
 const buffers=new MessageChannel();let buffer=new ArrayBuffer(8);new Uint8Array(buffer)[0]=42;
 const data={view:new Uint8Array(buffer)};data.self=data;
 const bufferDone=new Promise(resolve=>{buffers.port1.onmessage=e=>{check(e.data.self===e.data&&e.data.view[0]===42&&e.data.view.buffer.byteLength===8);resolve()}});
 buffers.port2.postMessage(data,{transfer:[buffer]});check(buffer.byteLength===0);
 await bufferDone;buffers.port1.close();buffers.port2.close();
 const large=new MessageChannel();const bytes=new Uint8Array(1048576);bytes[0]=17;bytes[bytes.length-1]=19;
 const largeDone=new Promise(resolve=>{large.port1.onmessage=e=>{check(e.data.bytes.length===1048576&&e.data.bytes[0]===17&&e.data.bytes[1048575]===19);resolve()}});
 large.port2.postMessage({bytes});bytes.fill(0);await largeDone;large.port1.close();large.port2.close();
 const parallelA=new MessageChannel(),parallelB=new MessageChannel();let countA=0,countB=0;
 const parallelDoneA=new Promise(resolve=>{parallelA.port1.onmessage=e=>{check(e.data===countA++);if(countA===64)resolve()}});
 const parallelDoneB=new Promise(resolve=>{parallelB.port1.onmessage=e=>{check(e.data===countB++);if(countB===64)resolve()}});
 for(let i=0;i<64;i++){parallelA.port2.postMessage(i);parallelB.port2.postMessage(i)}
 await Promise.all([parallelDoneA,parallelDoneB]);parallelA.port1.close();parallelA.port2.close();parallelB.port1.close();parallelB.port2.close();
 console.log('messaging delivery ok');
 const outer=new MessageChannel(),inner=new MessageChannel();
 inner.port1.postMessage('queued before transfer');
 const movedDone=new Promise(resolve=>{outer.port1.onmessage=e=>{
  const port=e.data.port;check(e.ports.length===1&&e.ports[0]===port&&Object.isFrozen(e.ports));
  port.onmessage=event=>{check(event.data==='queued before transfer');port.close();resolve()};
 }});
 outer.port2.postMessage({port:inner.port2},[inner.port2]);
 throws('DataCloneError',()=>structuredClone(inner.port2,{transfer:[inner.port2]}));
 await movedDone;outer.port1.close();outer.port2.close();inner.port1.close();inner.port2.close();
 const direct=new MessageChannel();
 const transferred=structuredClone({p:direct.port2},{transfer:[direct.port2]});
 const directDone=new Promise(resolve=>{transferred.p.onmessage=e=>{check(e.data==='direct');resolve()}});
 direct.port1.postMessage('direct');await directDone;
 transferred.p.close();direct.port1.close();direct.port2.close();
 const self=new MessageChannel();const untouched=new ArrayBuffer(1);
 throws('DataCloneError',()=>self.port1.postMessage(1,[untouched,self.port1]));check(untouched.byteLength===1);
 throws('DataCloneError',()=>self.port1.postMessage(()=>{}));
 self.port1.close();self.port2.close();
 const movedPair=new MessageChannel();
 throws('DataCloneError',()=>structuredClone(movedPair.port1));
 const pair=structuredClone([movedPair.port1,movedPair.port2],{transfer:[movedPair.port1,movedPair.port2]});
 const pairDone=new Promise(resolve=>{pair[0].onmessage=e=>{check(e.data===6);resolve()}});pair[1].postMessage(6);await pairDone;
 pair[0].close();pair[1].close();
 const failedPair=new MessageChannel(),failedBuffer=new ArrayBuffer(1);
 const failAfterTransfer=()=>structuredClone({get field(){structuredClone(failedBuffer,{transfer:[failedBuffer]});return 1}},{transfer:[failedPair.port2,failedBuffer]});
 if(offscript)throws('DataCloneError',failAfterTransfer);else failAfterTransfer();
 check(failedBuffer.byteLength===0);failedPair.port1.close();failedPair.port2.close();
 console.log('messaging transfer ok');
 const poisoned=new MessageChannel();let resolvePoison;
 const poisonDone=new Promise(r=>resolvePoison=r);
 const push=Array.prototype.push,then=Promise.prototype.then,iterator=Array.prototype[Symbol.iterator];
 poisoned.port1.onmessage=e=>{
  Array.prototype.push=push;Promise.prototype.then=then;Array.prototype[Symbol.iterator]=iterator;
  check(e.data.nested[2]===3);poisoned.port1.close();poisoned.port2.close();resolvePoison();
 };
 function forbidden(){throw Error('observed replaced intrinsic')}
 Array.prototype.push=forbidden;Promise.prototype.then=forbidden;Array.prototype[Symbol.iterator]=forbidden;
 poisoned.port2.postMessage({nested:[1,2,3]});
 await poisonDone;
 console.log('messaging intrinsics ok');
}
main().catch(e=>{console.log('FAIL',String(e));queueMicrotask(()=>{throw e})});
