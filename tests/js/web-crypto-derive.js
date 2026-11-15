// HKDF/PBKDF2 policy, byte output and derived key import.
(async function(){
 const s=crypto.subtle,log=console.log,hex=b=>Array.from(new Uint8Array(b),x=>x.toString(16).padStart(2,'0')).join('');
 const bytes=t=>new TextEncoder().encode(t),password=bytes('password'),salt=bytes('salt'),info=bytes('application');
 async function error(f){try{await f();return 'none'}catch(e){return e.name==='InvalidAccessException'?'InvalidAccessError':e.name}}
 for(const name of ['HKDF','PBKDF2']){
  const k=await s.importKey('raw',password,name,false,['deriveKey','deriveBits']);
  log('key',name,k.type,k.extractable,k.algorithm.name,Object.keys(k.algorithm).join(','),k.usages.join(','),Object.keys(k).length);
  for(const hash of ['SHA-1','SHA-256','SHA-384','SHA-512']){
   const a=name==='HKDF'?{name,hash,salt,info}:{name,hash,salt,iterations:3};
   const raw=await s.deriveBits(a,k,256);log('bits',name,hash,hex(raw));
   const h=await s.deriveKey(a,k,{name:'HMAC',hash:'SHA-256',length:256},true,['sign','verify']);
   const same=await s.importKey('raw',raw,{name:'HMAC',hash:'SHA-256'},true,['sign']);log('HMAC',h.algorithm.length,hex(await s.sign('HMAC',h,info))===hex(await s.sign('HMAC',same,info)));
   const aes=await s.deriveKey(a,k,{name:'AES-GCM',length:256},true,['encrypt','decrypt']);log('AES',hex(await s.exportKey('raw',aes))===hex(raw));
  }
  const a=name==='HKDF'?{name,hash:'SHA-256',salt,info}:{name,hash:'SHA-256',salt,iterations:1};
  const cloned=structuredClone(k);k.algorithm.name='changed';k.usages.length=0;log('clone',cloned.algorithm.name,cloned.usages.join(','),hex(await s.deriveBits(a,cloned,128))===hex(await s.deriveBits(a,k,128)));
  const savedPush=Array.prototype.push,savedThen=Promise.prototype.then,savedIter=Array.prototype[Symbol.iterator];Array.prototype.push=()=>{throw Error('push')};Promise.prototype.then=()=>{throw Error('then')};Array.prototype[Symbol.iterator]=()=>{throw Error('iterator')};
  const p=s.deriveBits(a,k,128);Array.prototype.push=savedPush;Promise.prototype.then=savedThen;Array.prototype[Symbol.iterator]=savedIter;log('captured',(await p).byteLength);
  const empty=await s.importKey('raw',new Uint8Array(),name,false,['deriveBits']);log('empty key',(await s.deriveBits(a,empty,128)).byteLength);
  log('errors',await error(()=>s.generateKey(name,false,['deriveBits'])),await error(()=>s.importKey('raw',password,name,true,['deriveBits'])),await error(()=>s.importKey('raw',password,name,false,[])),await error(()=>s.importKey('raw',password,name,false,['sign'])),await error(()=>s.importKey('jwk',{kty:'oct',k:'AQ'},name,false,['deriveBits'])),await error(()=>s.deriveBits(a,k,7)),await error(()=>s.deriveBits(a,k,null)),await error(()=>s.deriveBits(a,k)),await error(()=>s.deriveKey(a,k,{name:'AES-GCM',length:129},false,['encrypt'])));
  if(typeof JAWSM!=='undefined'){if(await error(()=>s.exportKey('raw',k))!=='NotSupportedError')throw Error('export policy');if((await s.deriveBits(a,k,0)).byteLength!==0)throw Error('zero length')}
 }
 const k=await s.importKey('raw',password,'PBKDF2',false,['deriveBits']);
 log('PBKDF errors',await error(()=>s.deriveBits({name:'PBKDF2',hash:'SHA-256',salt,iterations:0},k,128)),await error(()=>s.deriveBits({name:'PBKDF2',hash:'SHA-256',salt,iterations:-1},k,128)),await error(()=>s.deriveBits({name:'PBKDF2',hash:'SHA-256',salt},k,128)));
 const h=await s.importKey('raw',password,'HKDF',false,['deriveBits']);
 log('HKDF errors',await error(()=>s.deriveBits({name:'HKDF',hash:'SHA-256',salt,info},h,8161*8)),await error(()=>s.deriveBits({name:'HKDF',hash:'SHA-256',salt},h,128)),await error(()=>s.deriveBits({name:'HKDF',hash:'SHA-256',salt,info},k,128)));
})().catch(e=>{console.log('UNEXPECTED',e.name,e.message);throw e});
