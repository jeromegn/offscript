// The unit-local method read shares the data-property cache with named reads.
// A shape, descriptor, receiver or prototype change must retain full lookup.
function check(x){if(!x)throw Error('own method cache')}
function read(object){return object.f(3)}
const first={f(n){return n+1}},second={f(n){return n+10}};
for(let i=0;i<2000;i++)check(read(first)===4);
check(read(second)===13);
first.f=n=>n+20;check(read(first)===23);
let gets=0;Object.defineProperty(first,'f',{get(){gets++;return n=>n+30},configurable:true});
check(read(first)===33&&read(first)===33&&gets===2);
delete first.f;Object.setPrototypeOf(first,{f(n){return n+40}});check(read(first)===43);
const frozen=Object.freeze({f(n){return n+50}});for(let i=0;i<1000;i++)check(read(frozen)===53);
const proxy=new Proxy(frozen,{get(target,key,receiver){gets++;return Reflect.get(target,key,receiver)}});
const before=gets;check(read(proxy)===53&&gets===before+1);
const dictionary={};for(let i=0;i<200;i++)dictionary['p'+i]=i;dictionary.f=n=>n+60;check(read(dictionary)===63);
check(({f:Function.prototype.call}).f.call(n=>n+70,null,3)===73);
console.log('own method cache true');
