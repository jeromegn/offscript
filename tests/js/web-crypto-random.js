// OS-backed Web Crypto: brands, byte ranges, quotas and native reflection.
const log = console.log;
function error(f) { try { f(); return 'none'; } catch(e) { return e.name; } }
const cryptoValue = crypto;
log(crypto === cryptoValue, crypto.subtle === crypto.subtle);
const globalDescriptor=Object.getOwnPropertyDescriptor(globalThis,'crypto');log('global flags',globalDescriptor.enumerable,globalDescriptor.configurable);
log(Object.prototype.toString.call(crypto), Object.prototype.toString.call(crypto.subtle));
// Node implements these interface functions in JavaScript; native source
// assertions apply to Ferroscript.
if (typeof JAWSM !== 'undefined') {
  for(const x of [crypto,crypto.subtle])if(error(()=>structuredClone(x))!=='DataCloneError')throw Error('platform clone');
  if (!(crypto instanceof Crypto) || !(crypto.subtle instanceof SubtleCrypto)) throw Error('interface');
  for (const C of [Crypto, SubtleCrypto, CryptoKey]) {
    if (error(() => new C()) !== 'TypeError' || error(() => C()) !== 'TypeError') throw Error('illegal constructor');
    if (!Function.prototype.toString.call(C).includes('[native code]')) throw Error('constructor source');
  }
  for (const [C,n] of [[Crypto,'subtle'],[CryptoKey,'type'],[CryptoKey,'extractable'],[CryptoKey,'algorithm'],[CryptoKey,'usages']]) {
    const get=Object.getOwnPropertyDescriptor(C.prototype,n).get;
    if (error(()=>get.call({}))!=='TypeError'||!Function.prototype.toString.call(get).includes('[native code]')) throw Error('getter');
  }
}
for (const C of [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, BigInt64Array, BigUint64Array]) {
  const a=new C(64), b=crypto.getRandomValues(a);
  let changed=false; for(let i=0;i<a.length;i++) if(a[i]!==0 && a[i]!==0n) changed=true;
  log(C.name,b===a,changed,crypto.getRandomValues(new C(0)).length);
}
const b=new Uint8Array(128);b.fill(77);const v=new Uint8Array(b.buffer,16,64);crypto.getRandomValues(v);
log('offset',b[0],b[15],b[80],b[127],v.some(x=>x!==77));
log('limit',crypto.getRandomValues(new Uint8Array(65536)).length,error(()=>crypto.getRandomValues(new Uint8Array(65537))));
log('wide limit',error(()=>crypto.getRandomValues(new BigUint64Array(8193))));
log('floats',error(()=>crypto.getRandomValues(new Float32Array(1))),error(()=>crypto.getRandomValues(new Float64Array(1))));
const invalidName=typeof JAWSM!=='undefined'?'TypeError':'TypeMismatchError';
log('invalid',error(()=>crypto.getRandomValues())==='TypeError',error(()=>crypto.getRandomValues(null))===invalidName,error(()=>crypto.getRandomValues(new DataView(new ArrayBuffer(8))))==='TypeMismatchError',error(()=>crypto.getRandomValues(new ArrayBuffer(8)))===invalidName,error(()=>crypto.getRandomValues(new Proxy(new Uint8Array(1),{})))===invalidName);
log('receiver',error(()=>crypto.getRandomValues.call({},new Uint8Array(1))),error(()=>crypto.randomUUID.call({})));
const uuid=crypto.randomUUID();log('uuid',/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(uuid),uuid!==crypto.randomUUID());
// Hostile globals/prototypes cannot redirect the source of randomness.
const originalRandom=Math.random;Math.random=()=>{throw Error('Math.random used')};
log('independent',crypto.getRandomValues(new Uint8Array(16)).length,crypto.randomUUID().length);Math.random=originalRandom;
if (typeof JAWSM !== 'undefined') {
  for(const f of [crypto.getRandomValues,crypto.randomUUID]) if(!Function.prototype.toString.call(f).includes('[native code]')) throw Error('method source');
  for(const v of [new Uint8Array(new ArrayBuffer(8,{maxByteLength:16})),new Uint8Array(new SharedArrayBuffer(8))]) if(error(()=>crypto.getRandomValues(v))!=='TypeError')throw Error('IDL buffer restrictions');
  const initial=crypto;globalThis.crypto={replacement:true};if(!crypto.replacement)throw Error('replacement');globalThis.crypto=initial;
}
