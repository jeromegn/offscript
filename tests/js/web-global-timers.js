function check(x){if(!x)throw Error('web timers')}
const offscript=typeof JAWSM==='object';
for(const name of ['setTimeout','setInterval','clearTimeout','clearInterval']){
 const d=Object.getOwnPropertyDescriptor(globalThis,name);
 // Offscript lazy globals materialize on their first read.
 const fn=globalThis[name];
 check(typeof fn==='function');
 const actual=Object.getOwnPropertyDescriptor(globalThis,name);
 check(actual.writable&&actual.configurable);
 if(offscript)check(Function.prototype.toString.call(fn).includes('[native code]'));
}
const original=setTimeout;
let called=0;
function fake(a,b,c){check(a===1&&b===2&&c===3);called++;return 99}
globalThis.setTimeout=fake;
check(setTimeout(1,2,3)===99);
function shadow(setTimeout){return setTimeout(1,2,3)}
check(shadow(fake)===99);
globalThis.setTimeout=fake;
check(setTimeout((globalThis.setTimeout=original,1),2,3)===99);
check(called===3);
globalThis.setTimeout=original;
let invalid=false;try{setTimeout('bad',0)}catch(e){invalid=e instanceof TypeError}check(invalid);
if(offscript){
 for(const name of ['setTimeout','setInterval','clearTimeout','clearInterval']){
  let threw=false;try{globalThis[name].call({},()=>{},0)}catch(e){threw=e instanceof TypeError}check(threw);
 }
 const queue=[],delays=[];
 JAWSM.setAbortTimeout(function(callback,ms){
  check(Function.prototype.toString.call(callback).includes('[native code]'));
  const record={callback,active:true};queue.push(record);delays.push(ms);
  return ()=>{record.active=false};
 });
 let depth=0;
 function nested(){if(++depth<9)setTimeout(nested,0)}
 setTimeout(nested,0);
 while(queue.length){const r=queue.shift();if(r.active)r.callback()}
 check(delays.slice(0,6).every(x=>x===0)&&delays.slice(6).every(x=>x===4));
 const canceled=setTimeout(()=>{throw Error('canceled hook')},0);clearTimeout(canceled);
 check(!queue[0].active);queue.shift();
 let ticks=0;const intervalStart=delays.length;const interval=setInterval(()=>{if(++ticks===12)clearInterval(interval)},0);
 let previousCallback=null;
 while(queue.length){const r=queue.shift();if(r.active){if(previousCallback)check(previousCallback===r.callback);previousCallback=r.callback;r.callback()}}
 check(ticks===12&&delays.slice(intervalStart,intervalStart+6).every(x=>x===0)&&delays.slice(intervalStart+6).every(x=>x===4));
 JAWSM.setAbortTimeout(null);
}
const canceled=setTimeout(()=>{throw Error('not cleared')},1000000);
clearInterval(canceled);
clearTimeout(undefined);clearInterval(-1);
console.log('timers sync ok');
const order=[];
setTimeout(function(a,b){check(a==='a'&&b===42);if(offscript)check(this===globalThis);order.push('first');queueMicrotask(()=>order.push('micro'));},0,'a',42);
globalThis.setTimeout(()=>{
 order.push('second');check(order.join()==='first,micro,second');console.log('timers tasks ok');
 let n=0;const id=setInterval(function(a){check(a===9);a=10;arguments[0]=11;n++;if(n===2){clearTimeout(id);console.log('timers interval ok')}},0,9);
},0);
