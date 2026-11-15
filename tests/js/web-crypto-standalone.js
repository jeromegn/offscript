// Crypto-only standalone roots also retain their private byte/error services.
(async()=>{
 console.log(typeof Crypto,typeof SubtleCrypto,typeof CryptoKey,typeof crypto);
 console.log(crypto.randomUUID().length);
 const s=crypto.subtle,data=new Uint8Array([1,2,3]);
 console.log(Array.from(new Uint8Array(await s.digest('SHA-256',data)),x=>x.toString(16).padStart(2,'0')).join(''));
 const key=await s.importKey('raw',new Uint8Array(32),{name:'HMAC',hash:'SHA-256'},true,['sign']);
 const wrapping=await s.importKey('raw',new Uint8Array(16),'AES-GCM',false,['wrapKey','unwrapKey']);
 const algorithm={name:'AES-GCM',iv:new Uint8Array(16),tagLength:32};
 const bytes=await s.wrapKey('jwk',key,wrapping,algorithm);
 const copy=await s.unwrapKey('jwk',bytes,wrapping,algorithm,{name:'HMAC',hash:'SHA-256'},false,['sign']);
 console.log(copy.type,copy.extractable,copy.algorithm.name,(await s.sign('HMAC',copy,data)).byteLength);
 try{await s.digest('unknown',data)}catch(e){console.log(e.name,Object.prototype.toString.call(e))}
})().catch(e=>{console.log('FAIL',e.name,e.message);throw e});
