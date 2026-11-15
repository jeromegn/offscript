// Digests, HMAC, CryptoKey policy and within-realm cloning.
(async function(){
 const subtle=crypto.subtle,log=console.log;
 const originalCreate=Object.create,originalFloor=Math.floor,originalFinite=Number.isFinite,originalSymbol=Symbol;
 const poison=()=>{throw Error('replaced intrinsic')};
 Object.create=poison;Math.floor=poison;Number.isFinite=poison;globalThis.Symbol={};
 const cold=subtle.digest('SHA-256',new Uint8Array([1,2,3]));
 Object.create=originalCreate;Math.floor=originalFloor;Number.isFinite=originalFinite;globalThis.Symbol=originalSymbol;
 log('cold primordials',(await cold).byteLength);
 const hex=b=>Array.from(new Uint8Array(b),x=>x.toString(16).padStart(2,'0')).join('');
 const bytes=new TextEncoder().encode('The quick brown fox jumps over the lazy dog');
 async function error(f){try{const p=f();if(!(p instanceof Promise))throw Error('not promise');await p;return 'none'}catch(e){return e.name==='InvalidAccessException'?'InvalidAccessError':e.name}}
 for(const name of ['SHA-1','SHA-256','SHA-384','SHA-512']){
  log(name,hex(await subtle.digest(name,bytes)),hex(await subtle.digest({name:name.toLowerCase()},new Uint8Array())));
  const k=await subtle.importKey('raw',new TextEncoder().encode('key'),{name:'HMAC',hash:name},true,['verify','sign','verify']);
  const sig=await subtle.sign('hmac',k,bytes);log('HMAC',name,hex(sig),await subtle.verify('HMAC',k,sig,bytes),await subtle.verify('HMAC',k,new Uint8Array(1),bytes));
  const bad=new Uint8Array(new Uint8Array(sig));bad[0]^=1;log('tamper',await subtle.verify('HMAC',k,bad,bytes));
  const jwk=await subtle.exportKey('jwk',k);log('jwk',jwk.kty,jwk.alg,jwk.ext,jwk.key_ops.join(','),jwk.k);
  const imported=await subtle.importKey('jwk',jwk,{name:'HMAC',hash:name},true,['sign']);log('roundtrip',hex(await subtle.sign('HMAC',imported,bytes))===hex(sig));
 }
 const key=await subtle.importKey('raw',new Uint8Array([1,2,3]),{name:'HMAC',hash:'SHA-256'},false,['sign']);
 log('key',key.type,key.extractable,key.algorithm.name,key.algorithm.length,key.algorithm.hash.name,key.usages.join(','),Object.keys(key).length,Object.prototype.toString.call(key));
 log('cache',key.algorithm===key.algorithm,key.usages===key.usages);
 log('policy',await error(()=>subtle.exportKey('raw',key)),await error(()=>subtle.verify('HMAC',key,new Uint8Array(32),bytes)),await error(()=>subtle.sign('HMAC',{},bytes)));
 const sig=hex(await subtle.sign('HMAC',key,bytes));
 key.algorithm.name='AES-GCM';key.algorithm.hash.name='SHA-1';key.usages.push('verify');
 log('slots',hex(await subtle.sign('HMAC',key,bytes))===sig,await error(()=>subtle.verify('HMAC',key,new Uint8Array(32),bytes)));
 const clone=structuredClone({key:key,alias:key});log('clone',clone.key!==key,clone.key===clone.alias,clone.key.algorithm.name,clone.key.algorithm.hash.name,clone.key.usages.join(','),hex(await subtle.sign('HMAC',clone.key,bytes))===sig,await error(()=>subtle.exportKey('raw',clone.key)));
 for(const h of ['SHA-1','SHA-256','SHA-384','SHA-512']){const k=await subtle.generateKey({name:'HMAC',hash:h},true,['sign','verify']);log('generated',h,k.algorithm.length,(await subtle.exportKey('raw',k)).byteLength,await subtle.verify('HMAC',k,await subtle.sign('HMAC',k,bytes),bytes))}
 const data=new Uint8Array([1,2,3,4,5]);const view=new DataView(data.buffer,1,3);log('view',hex(await subtle.digest('SHA-256',view))===hex(await subtle.digest('SHA-256',new Uint8Array([2,3,4]))));
 const copy=new Uint8Array([1,2,3]);const p=subtle.digest('SHA-256',copy);copy.fill(0);log('snapshot',hex(await p)===hex(await subtle.digest('SHA-256',new Uint8Array([1,2,3]))));
 const during=new Uint8Array([1,2,3]);const d=subtle.digest({get name(){during[0]=4;return 'SHA-256'}},during);log('during',hex(await d)===hex(await subtle.digest('SHA-256',new Uint8Array([4,2,3]))));
 log('large',hex(await subtle.digest('SHA-256',new Uint8Array(1048576))));
 log('digest errors',await error(()=>subtle.digest('sha256',bytes)),await error(()=>subtle.digest({},bytes)),await error(()=>subtle.digest(Symbol(),bytes)),await error(()=>subtle.digest('SHA-256',{})),await error(()=>subtle.digest.call({},'SHA-256',bytes)));
 log('key errors',await error(()=>subtle.generateKey({name:'HMAC',hash:'SHA-256'},false,[])),await error(()=>subtle.generateKey({name:'HMAC',hash:'SHA-256',length:0},false,['sign'])),await error(()=>subtle.generateKey({name:'HMAC',hash:'SHA-256'},false,['encrypt'])),await error(()=>subtle.importKey('raw',new Uint8Array(),{name:'HMAC',hash:'SHA-256'},false,['sign'])),await error(()=>subtle.importKey('raw',new Uint8Array(1),{name:'HMAC',hash:'SHA-256',length:16},false,['sign'])));
 const future=await subtle.importKey('jwk',{kty:'oct',k:'AQID',key_ops:['sign','future-op']},{name:'HMAC',hash:'SHA-256'},false,['sign']);log('JWK future',future.usages.join(','));
 const base={kty:'oct',k:'AQID',alg:'HS256',key_ops:['sign'],ext:true};
 log('jwk errors',await error(()=>subtle.importKey('jwk',{...base,kty:'EC'},{name:'HMAC',hash:'SHA-256'},true,['sign'])),await error(()=>subtle.importKey('jwk',{...base,alg:'HS512'},{name:'HMAC',hash:'SHA-256'},true,['sign'])),await error(()=>subtle.importKey('jwk',{...base,key_ops:['verify']},{name:'HMAC',hash:'SHA-256'},true,['sign'])),await error(()=>subtle.importKey('jwk',{...base,ext:false},{name:'HMAC',hash:'SHA-256'},true,['sign'])),await error(()=>subtle.importKey('jwk',{...base,key_ops:['sign','sign']},{name:'HMAC',hash:'SHA-256'},true,['sign'])));
 const savedPush=Array.prototype.push,savedThen=Promise.prototype.then,savedIter=Array.prototype[Symbol.iterator];
 Array.prototype.push=()=>{throw Error('push')};Promise.prototype.then=()=>{throw Error('then')};Array.prototype[Symbol.iterator]=()=>{throw Error('iterator')};
 const safe=subtle.sign('HMAC',key,bytes),hash=subtle.digest('SHA-256',bytes);
 Array.prototype.push=savedPush;Promise.prototype.then=savedThen;Array.prototype[Symbol.iterator]=savedIter;
 log('captured',hex(await safe)===sig,(await hash).byteLength);
 if(typeof JAWSM!=='undefined'){
  const partial=await subtle.importKey('raw',new Uint8Array([255]),{name:'HMAC',hash:'SHA-256',length:7},true,['sign']);const padded=await subtle.importKey('raw',new Uint8Array([254]),{name:'HMAC',hash:'SHA-256'},false,['sign']);if(hex(await subtle.exportKey('raw',partial))!=='fe'||hex(await subtle.sign('HMAC',partial,bytes))!==hex(await subtle.sign('HMAC',padded,bytes)))throw Error('partial key bits');
  const hidden=['namedCurve','modulusLength','exponent','hash'];for(const name of hidden)Object.defineProperty(Object.prototype,name,{configurable:true,get:poison,set:poison});
  let imported;try{imported=subtle.importKey('raw',new Uint8Array([1]),{name:'HMAC',hash:'SHA-256'},false,['sign']);const c=structuredClone(key);if(c.algorithm.name!=='HMAC')throw Error('clone policy')}finally{for(const name of hidden)delete Object.prototype[name]}await imported;
 }
 if(typeof JAWSM!=='undefined'){try{await subtle.exportKey('raw',key);throw Error('extracted')}catch(e){if(e.name!=='InvalidAccessError')throw e}}
 if(typeof JAWSM!=='undefined')for(const n of ['digest','sign','verify','generateKey','importKey','exportKey','encrypt','decrypt','deriveBits','deriveKey','wrapKey','unwrapKey'])if(!Function.prototype.toString.call(subtle[n]).includes('[native code]'))throw Error('source '+n);
})().catch(e=>{console.log('UNEXPECTED',e.name,e.message);throw e});
