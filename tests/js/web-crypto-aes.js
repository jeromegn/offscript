// Symmetric encryption, authentication, key policy and wrapping.
(async function(){
 const s=crypto.subtle,log=console.log,hex=b=>Array.from(new Uint8Array(b),x=>x.toString(16).padStart(2,'0')).join('');
 async function error(f){try{await f();return 'none'}catch(e){return e.name==='InvalidAccessException'?'InvalidAccessError':e.name}}
 if(typeof JAWSM!=='undefined'){const order=[];s.digest('SHA-256',new Uint8Array()).then(()=>order.push('crypto'));Promise.resolve().then(()=>order.push('other'));await Promise.resolve();await Promise.resolve();if(order.join(',')!=='other,crypto')throw Error('settlement ordering')}
 const data=new Uint8Array(37);for(let i=0;i<data.length;i++)data[i]=i;
 for(const name of ['AES-GCM','AES-CBC','AES-CTR','AES-KW'])for(const length of [128,192,256]){
  const usages=name==='AES-KW'?['wrapKey','unwrapKey']:['encrypt','decrypt','wrapKey','unwrapKey'];
  const k=await s.importKey('raw',new Uint8Array(length/8),name,true,usages),j=await s.exportKey('jwk',k),k2=await s.importKey('jwk',j,name,true,usages);
  log('key',name,length,k.type,k.extractable,k.algorithm.name,k.algorithm.length,j.alg,j.kty,(await s.exportKey('raw',k2)).byteLength);
  if(name!=='AES-KW'){
   const a=name==='AES-GCM'?{name,iv:new Uint8Array(12),additionalData:new Uint8Array([1,2,3])}:name==='AES-CBC'?{name,iv:new Uint8Array(16)}:{name,counter:new Uint8Array(16),length:64};
   const encrypted=await s.encrypt(a,k,data);log('cipher',hex(encrypted),hex(await s.decrypt(a,k2,encrypted))===hex(data));
   const wrapped=await s.wrapKey('raw',k,k2,a),unwrapped=await s.unwrapKey('raw',wrapped,k2,a,name,true,usages);log('wrap',hex(await s.exportKey('raw',unwrapped))===hex(await s.exportKey('raw',k)));
   const jw=await s.wrapKey('jwk',k,k2,a),ju=await s.unwrapKey('jwk',jw,k2,a,name,true,usages);log('wrap jwk',(await s.exportKey('jwk',ju)).k===j.k);
  }else{
   const target=await s.importKey('raw',new Uint8Array(16),'AES-GCM',true,['encrypt']),w=await s.wrapKey('raw',target,k,name),u=await s.unwrapKey('raw',w,k,name,'AES-GCM',true,['encrypt']);log('kw',hex(w),hex(await s.exportKey('raw',u))===hex(await s.exportKey('raw',target)));const jw=await s.wrapKey('jwk',target,k,name),ju=await s.unwrapKey('jwk',jw,k,name,'AES-GCM',true,['encrypt']);log('kw jwk',(await s.exportKey('jwk',ju)).k===(await s.exportKey('jwk',target)).k);
  }
  const generated=await s.generateKey({name,length},false,usages);log('generate',generated.algorithm.length,await error(()=>s.exportKey('raw',generated)));
  const clone=structuredClone(k);k.algorithm.name='broken';k.usages.length=0;log('clone',clone.algorithm.name,clone.usages.join(','));
 }
 const gcm=await s.importKey('raw',new Uint8Array(16),'AES-GCM',true,['encrypt','decrypt','wrapKey','unwrapKey']);
 for(const tagLength of [32,64,96,104,112,120,128]){const a={name:'AES-GCM',iv:new Uint8Array(12),tagLength},c=await s.encrypt(a,gcm,data);log('tag',tagLength,c.byteLength,hex(await s.decrypt(a,gcm,c))===hex(data));const bad=new Uint8Array(c);bad[0]^=1;log('bad tag',await error(()=>s.decrypt(a,gcm,bad)))}
 for(const n of [1,8,16,32]){const a={name:'AES-GCM',iv:new Uint8Array(n)};if(n>=12){const c=await s.encrypt(a,gcm,data);log('IV',n,hex(c),hex(await s.decrypt(a,gcm,c))===hex(data))}else if(typeof JAWSM!=='undefined'){const c=await s.encrypt(a,gcm,data);if(hex(await s.decrypt(a,gcm,c))!==hex(data))throw Error('short IV')}}
 if(typeof JAWSM!=='undefined'){for(const n of [33,128])if(await error(()=>s.encrypt({name:'AES-GCM',iv:new Uint8Array(n)},gcm,data))!=='OperationError')throw Error('IV bound')}
 const ctr=await s.importKey('raw',new Uint8Array(16),'AES-CTR',false,['encrypt','decrypt']);
 for(const length of [1,2,7,8,9,32,64,127,128]){const counter=new Uint8Array(16);counter.fill(255);const a={name:'AES-CTR',counter,length},input=new Uint8Array(length===1?32:48),c=await s.encrypt(a,ctr,input);log('counter',length,hex(c),hex(await s.decrypt(a,ctr,c))===hex(input))}
 log('counter overflow',await error(()=>s.encrypt({name:'AES-CTR',counter:new Uint8Array(16),length:1},ctr,new Uint8Array(33))));
 const cbc=await s.importKey('raw',new Uint8Array(16),'AES-CBC',false,['encrypt','decrypt']);for(const n of [0,1,15,16,17,1024]){const a={name:'AES-CBC',iv:new Uint8Array(16)},c=await s.encrypt(a,cbc,new Uint8Array(n));log('padding',n,c.byteLength,(await s.decrypt(a,cbc,c)).byteLength)}
 const large=new Uint8Array(1048576),a={name:'AES-GCM',iv:new Uint8Array(12)};log('large',(await s.decrypt(a,gcm,await s.encrypt(a,gcm,large))).byteLength);
 log('errors',await error(()=>s.encrypt({name:'AES-GCM',iv:new Uint8Array(0)},gcm,data)),await error(()=>s.encrypt({name:'AES-GCM',iv:new Uint8Array(12),tagLength:40},gcm,data)),await error(()=>s.decrypt(a,gcm,new Uint8Array(1))),await error(()=>s.encrypt({name:'AES-CBC',iv:new Uint8Array(15)},cbc,data)),await error(()=>s.decrypt({name:'AES-CBC',iv:new Uint8Array(16)},cbc,new Uint8Array())),await error(()=>s.encrypt({name:'AES-CTR',counter:new Uint8Array(15),length:64},ctr,data)),await error(()=>s.encrypt('AES-KW',gcm,data)));
 log('key errors',await error(()=>s.generateKey({name:'AES-GCM',length:129},false,['encrypt'])),await error(()=>s.generateKey({name:'AES-KW',length:128},false,['encrypt'])),await error(()=>s.generateKey({name:'AES-GCM',length:128},false,[])),await error(()=>s.importKey('raw',new Uint8Array(15),'AES-GCM',true,['encrypt'])));
 const j=await s.exportKey('jwk',gcm);log('jwk errors',await error(()=>s.importKey('jwk',{...j,alg:'A256GCM'},'AES-GCM',true,['encrypt'])),await error(()=>s.importKey('jwk',{...j,use:'sig'},'AES-GCM',true,['encrypt'])),await error(()=>s.importKey('jwk',{...j,key_ops:['decrypt']},'AES-GCM',true,['encrypt'])));
 const savedStringify=JSON.stringify,savedParse=JSON.parse,savedPush=Array.prototype.push;JSON.stringify=()=>{throw Error('stringify')};JSON.parse=()=>{throw Error('parse')};Array.prototype.push=()=>{throw Error('push')};
 const wrapped=s.wrapKey('jwk',gcm,gcm,a);JSON.stringify=savedStringify;JSON.parse=savedParse;Array.prototype.push=savedPush;log('captured wrap',(await wrapped).byteLength>16);
 if(typeof JAWSM!=='undefined'){
  const poison=()=>{throw Error('prototype observed')},oldIter=Array.prototype[Symbol.iterator],usages=['encrypt'];Object.defineProperty(usages,Symbol.iterator,{value:oldIter});
  Object.prototype.toJSON=poison;Array.prototype.toJSON=poison;Array.prototype[Symbol.iterator]=poison;
  try{const w=await s.wrapKey('jwk',gcm,gcm,a);const u=await s.unwrapKey('jwk',w,gcm,a,'AES-GCM',true,usages);if(u.algorithm.name!=='AES-GCM')throw Error('unwrap')}finally{delete Object.prototype.toJSON;delete Array.prototype.toJSON;Array.prototype[Symbol.iterator]=oldIter}
 }

})().catch(e=>{console.log('UNEXPECTED',e.name,e.message);throw e});
