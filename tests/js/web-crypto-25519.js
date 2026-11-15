(async()=>{
 const s=crypto.subtle,message=new TextEncoder().encode('secure curves');
 const hex=b=>Array.from(new Uint8Array(b),x=>x.toString(16).padStart(2,'0')).join('');
 async function error(f){try{await f();return 'none'}catch(e){return e.name==='InvalidAccessException'?'InvalidAccessError':e.name}}
 const pair=await s.generateKey('Ed25519',true,['sign','verify']);const sig=await s.sign('Ed25519',pair.privateKey,message);
 console.log('Ed25519',sig.byteLength,await s.verify('Ed25519',pair.publicKey,sig,message),await s.verify('Ed25519',pair.publicKey,sig,new Uint8Array()));
 for(const format of ['raw','spki','jwk']){const value=await s.exportKey(format,pair.publicKey),key=await s.importKey(format,value,'Ed25519',true,['verify']);console.log('public',format,await s.verify('Ed25519',key,sig,message))}
 for(const format of ['pkcs8','jwk']){const value=await s.exportKey(format,pair.privateKey),key=await s.importKey(format,value,'Ed25519',false,['sign']);console.log('private',format,hex(await s.sign('Ed25519',key,message))===hex(sig),await error(()=>s.exportKey(format,key)))}
 const clone=structuredClone(pair.privateKey);pair.privateKey.algorithm.name='changed';pair.privateKey.usages.length=0;console.log('clone',clone.algorithm.name,clone.usages[0],hex(await s.sign('Ed25519',clone,message))===hex(sig));
 const p=await s.generateKey('X25519',true,['deriveBits','deriveKey']),q=await s.generateKey('X25519',false,['deriveBits']);const bits=await s.deriveBits({name:'X25519',public:q.publicKey},p.privateKey,null);console.log('X25519',bits.byteLength,hex(bits)===hex(await s.deriveBits({name:'X25519',public:p.publicKey},q.privateKey,null)));
 for(const format of ['raw','spki','jwk']){const key=await s.importKey(format,await s.exportKey(format,q.publicKey),'X25519',true,[]);console.log('X public',format,hex(bits)===hex(await s.deriveBits({name:'X25519',public:key},p.privateKey,null)))}
 for(const format of ['pkcs8','jwk']){const key=await s.importKey(format,await s.exportKey(format,p.privateKey),'X25519',false,['deriveBits']);console.log('X private',format,hex(bits)===hex(await s.deriveBits({name:'X25519',public:q.publicKey},key,null)))}
 const aes=await s.deriveKey({name:'X25519',public:q.publicKey},p.privateKey,{name:'AES-GCM',length:128},true,['encrypt']);console.log('derive key',hex(await s.exportKey('raw',aes))===hex(bits.slice(0,16)));
 const w=await s.generateKey({name:'AES-GCM',length:128},false,['wrapKey','unwrapKey']),a={name:'AES-GCM',iv:new Uint8Array(12)};const wrapped=await s.wrapKey('jwk',clone,w,a),u=await s.unwrapKey('jwk',wrapped,w,a,'Ed25519',false,['sign']);console.log('wrap',hex(await s.sign('Ed25519',u,message))===hex(sig));
 const zero=await s.importKey('raw',new Uint8Array(32),'X25519',false,[]);console.log('zero agreement',await error(()=>s.deriveBits({name:'X25519',public:zero},p.privateKey,128)));
 console.log('errors',await error(()=>s.generateKey('Ed25519',true,['verify'])),await error(()=>s.generateKey('X25519',true,['sign'])),await error(()=>s.importKey('raw',new Uint8Array(31),'Ed25519',true,['verify'])),await error(()=>s.sign('Ed25519',pair.publicKey,message)),await error(()=>s.deriveBits({name:'X25519',public:q.publicKey},p.privateKey,257)));
 if(typeof JAWSM!=='undefined'){const j=await s.exportKey('jwk',clone);if(j.alg!=='Ed25519')throw Error('canonical alg');const invalid=await s.importKey('raw',new Uint8Array(32).fill(255),'Ed25519',false,['verify']);if(await s.verify('Ed25519',invalid,new Uint8Array(64),message))throw Error('invalid point')}
})().catch(e=>{console.log('FAIL',e.name,e.message);throw e});
