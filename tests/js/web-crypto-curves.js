(async()=>{
const s=crypto.subtle,data=new TextEncoder().encode('curve verification'),hashes=['SHA-1','SHA-256','SHA-384','SHA-512'];
function hex(b){return Array.from(new Uint8Array(b),x=>x.toString(16).padStart(2,'0')).join('')}
async function error(name,f){try{await f();console.log('FAIL',name)}catch(e){console.log('error',e.name==='InvalidAccessException'?'InvalidAccessError':e.name)}}
for(const namedCurve of ['P-256','P-384','P-521']){
 const a={name:'ECDSA',namedCurve},pair=await s.generateKey(a,true,['sign','verify']);
 console.log(namedCurve,pair.privateKey.type,pair.publicKey.type,pair.publicKey.extractable,pair.privateKey.algorithm.namedCurve);
 for(const hash of hashes){const sig=await s.sign({name:'ECDSA',hash},pair.privateKey,data);console.log(hash,sig.byteLength,await s.verify({name:'ECDSA',hash},pair.publicKey,sig,data),await s.verify({name:'ECDSA',hash},pair.publicKey,sig,new Uint8Array([0])))}
 for(const format of ['raw','spki','jwk']){const exported=await s.exportKey(format,pair.publicKey),key=await s.importKey(format,exported,a,true,['verify']);const sig=await s.sign({name:'ECDSA',hash:'SHA-256'},pair.privateKey,data);console.log('public',format,await s.verify({name:'ECDSA',hash:'SHA-256'},key,sig,data))}
 for(const format of ['pkcs8','jwk']){const exported=await s.exportKey(format,pair.privateKey),key=await s.importKey(format,exported,a,true,['sign']);const sig=await s.sign({name:'ECDSA',hash:'SHA-256'},key,data);console.log('private',format,await s.verify({name:'ECDSA',hash:'SHA-256'},pair.publicKey,sig,data))}
 const clone=structuredClone(pair.privateKey);pair.privateKey.algorithm.namedCurve='bad';pair.privateKey.usages[0]='bad';console.log('clone',clone.algorithm.namedCurve,clone.usages[0],(await s.sign({name:'ECDSA',hash:'SHA-256'},clone,data)).byteLength);
 const dh={name:'ECDH',namedCurve},x=await s.generateKey(dh,true,['deriveBits','deriveKey']),y=await s.generateKey(dh,false,['deriveBits']);
 const one=await s.deriveBits({name:'ECDH',public:y.publicKey},x.privateKey,null),two=await s.deriveBits({name:'ECDH',public:x.publicKey},y.privateKey,null);console.log('derive',one.byteLength,hex(one)===hex(two));
 const dk=await s.deriveKey({name:'ECDH',public:y.publicKey},x.privateKey,{name:'AES-GCM',length:128},true,['encrypt']);console.log('derive key',hex(await s.exportKey('raw',dk))===hex(one.slice(0,16)));
 const wrappedBy=await s.generateKey({name:'AES-GCM',length:128},true,['wrapKey','unwrapKey']),iv=new Uint8Array(12);const wrapped=await s.wrapKey('jwk',clone,wrappedBy,{name:'AES-GCM',iv});const unwrapped=await s.unwrapKey('jwk',wrapped,wrappedBy,{name:'AES-GCM',iv},a,false,['sign']);console.log('wrapped',unwrapped.type,unwrapped.extractable,(await s.sign({name:'ECDSA',hash:'SHA-256'},unwrapped,data)).byteLength);
 await error('private export',()=>s.exportKey('pkcs8',y.privateKey));await error('public derive',()=>s.deriveBits({name:'ECDH',public:y.publicKey},x.publicKey,128));
}
await error('bad curve',()=>s.generateKey({name:'ECDSA',namedCurve:'P-257'},true,['sign']));
await error('empty private',()=>s.generateKey({name:'ECDSA',namedCurve:'P-256'},true,['verify']));
await error('bad point',()=>s.importKey('raw',new Uint8Array(65),{name:'ECDSA',namedCurve:'P-256'},true,['verify']));
if(typeof JAWSM!=='undefined'&&!crypto.subtle.sign.toString().includes('[native code]'))throw new Error('native metadata');console.log('native metadata');
if(typeof JAWSM!=='undefined'){
 const short=new Uint8Array(66);short.set([0x30,0x40,2,1,0,0x30,0x13,6,7,0x2a,0x86,0x48,0xce,0x3d,2,1,6,8,0x2a,0x86,0x48,0xce,0x3d,3,1,7,4,0x26,0x30,0x24,2,1,1,4,0x1f]);short[65]=1;let invalid=false;try{await s.importKey('pkcs8',short,{name:'ECDSA',namedCurve:'P-256'},false,['sign'])}catch(e){invalid=e.name==='DataError'}if(!invalid)throw Error('short SEC1 scalar');
 const pair=await s.generateKey({name:'ECDSA',namedCurve:'P-256'},true,['sign','verify']),a={name:'ECDSA',hash:'SHA-256'};
 const then=Promise.prototype.then,push=Array.prototype.push,iter=Array.prototype[Symbol.iterator],poison=()=>{throw Error('intrinsic observed')};
 function protectedCall(f){Promise.prototype.then=poison;Array.prototype.push=poison;Array.prototype[Symbol.iterator]=poison;Object.prototype.toJSON=poison;Array.prototype.toJSON=poison;try{return f()}finally{Promise.prototype.then=then;Array.prototype.push=push;Array.prototype[Symbol.iterator]=iter;delete Object.prototype.toJSON;delete Array.prototype.toJSON}}
 const sig=await protectedCall(()=>s.sign(a,pair.privateKey,data));if(!await protectedCall(()=>s.verify(a,pair.publicKey,sig,data)))throw Error('signature');const j=await protectedCall(()=>s.exportKey('jwk',pair.privateKey));const usage=['sign'];Object.defineProperty(usage,Symbol.iterator,{value:iter});Object.defineProperty(j.key_ops,Symbol.iterator,{value:iter});const key=await protectedCall(()=>s.importKey('jwk',j,{name:'ECDSA',namedCurve:'P-256'},false,usage));if(key.type!=='private')throw Error('import');
}
})().catch(e=>{console.log('FAIL',e.name,e.message)});
