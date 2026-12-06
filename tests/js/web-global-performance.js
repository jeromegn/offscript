function check(x){if(!x)throw Error('web performance')}
const offscript=typeof JAWSM==='object';
check(typeof performance==='object' && typeof Performance==='function');
check(performance instanceof Performance && performance instanceof EventTarget);
check(Object.prototype.toString.call(performance)==='[object Performance]');
check(Object.getPrototypeOf(Performance.prototype)===EventTarget.prototype);
let invalid=false;try{new Performance()}catch(e){invalid=e instanceof TypeError}check(invalid);
const before=performance.now(),origin=performance.timeOrigin;
check(typeof before==='number' && before>=0 && typeof origin==='number' && origin>0);
check(performance.now()>=before && performance.timeOrigin===origin);
check(Math.abs(origin+performance.now()-Date.now())<10000);
const json=performance.toJSON();check(json.timeOrigin===origin);
let events=0;performance.addEventListener('test',()=>events++);performance.dispatchEvent(new Event('test'));check(events===1);
if(offscript){
 check(Object.keys(json).join()==='timeOrigin');
 for(const fn of [Performance,performance.now,performance.toJSON,Object.getOwnPropertyDescriptor(Performance.prototype,'timeOrigin').get]){
  check(Function.prototype.toString.call(fn).includes('[native code]'));
 }
 invalid=false;try{performance.now.call({})}catch(e){invalid=e instanceof TypeError}check(invalid);
 let clock=1.23456;
 JAWSM.setPerformanceClock({now:()=>clock,timeOrigin:1000});
 check(performance.now()===1.234 && performance.timeOrigin===1000);
 clock=0;check(performance.now()===1.234);
 clock=2;check(performance.now()===2);
 check(new Event('clock').timeStamp===2);
 JAWSM.setPerformanceClock(null);
 check(performance.now()>=0 && performance.timeOrigin>1000);
}
const saved=performance;globalThis.performance={now(){return 7}};check(performance.now()===7);globalThis.performance=saved;
console.log('performance ok');
