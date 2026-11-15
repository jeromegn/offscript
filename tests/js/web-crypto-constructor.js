// A constructor reference keeps the interface without requiring a service instance.
const proto=Crypto.prototype;
console.log(Crypto.name,Crypto.length,proto.constructor===Crypto);
console.log(Object.getOwnPropertyNames(proto).sort().join(','));
const d=Object.getOwnPropertyDescriptor(proto,'subtle');
console.log(d.get.name,d.enumerable,d.configurable);
for(const [name,fn] of [['construct',()=>new Crypto()],['call',()=>Crypto()],['random',()=>proto.randomUUID()],['values',()=>proto.getRandomValues(new Uint8Array(4))],['getter',()=>d.get.call(proto)]]){
 try{fn();console.log(name,'FAIL')}catch(e){console.log(name,e.name)}
}
console.log(Object.create(proto) instanceof Crypto);
