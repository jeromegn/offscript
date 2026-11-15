(async()=>{
 const s=crypto.subtle,data=new TextEncoder().encode('RSA message'),hashes=['SHA-1','SHA-256','SHA-384','SHA-512'];
 const hex=b=>Array.from(new Uint8Array(b),x=>x.toString(16).padStart(2,'0')).join('');
 async function error(f){try{await f();return 'none'}catch(e){return e.name==='InvalidAccessException'?'InvalidAccessError':e.name}}
 for(const name of ['RSASSA-PKCS1-v1_5','RSA-PSS']){
  for(const hash of hashes){const pair=await s.generateKey({name,hash,modulusLength:1024,publicExponent:new Uint8Array([1,0,1])},true,['sign','verify']),a=name==='RSA-PSS'?{name,saltLength:16}:name;
   const sig=await s.sign(a,pair.privateKey,data);console.log('signature',name,hash,sig.byteLength,await s.verify(a,pair.publicKey,sig,data),await s.verify(a,pair.publicKey,sig,new Uint8Array()));
   for(const format of ['spki','jwk']){const key=await s.importKey(format,await s.exportKey(format,pair.publicKey),{name,hash},true,['verify']);console.log('public',format,await s.verify(a,key,sig,data))}
   for(const format of ['pkcs8','jwk']){const key=await s.importKey(format,await s.exportKey(format,pair.privateKey),{name,hash},false,['sign']);console.log('private',format,await s.verify(a,pair.publicKey,await s.sign(a,key,data),data),await error(()=>s.exportKey(format,key)))}
   const clone=structuredClone(pair.privateKey);pair.privateKey.algorithm.name='changed';pair.privateKey.algorithm.publicExponent.fill(0);pair.privateKey.usages.length=0;console.log('clone',clone.algorithm.name,hex(clone.algorithm.publicExponent),await s.verify(a,pair.publicKey,await s.sign(a,clone,data),data));
  }
 }
 for(const hash of hashes){const name='RSA-OAEP',pair=await s.generateKey({name,hash,modulusLength:2048,publicExponent:new Uint8Array([1,0,1])},true,['encrypt','decrypt','wrapKey','unwrapKey']),a={name,label:new Uint8Array([255,0,1,128])};
  const encrypted=await s.encrypt(a,pair.publicKey,data);console.log('cipher',hash,encrypted.byteLength,hex(await s.decrypt(a,pair.privateKey,encrypted))===hex(data),await error(()=>s.decrypt(name,pair.privateKey,encrypted)));
  for(const format of ['spki','jwk']){const key=await s.importKey(format,await s.exportKey(format,pair.publicKey),{name,hash},true,['encrypt']);console.log('OAEP public',format,hex(await s.decrypt(a,pair.privateKey,await s.encrypt(a,key,data)))===hex(data))}
  for(const format of ['pkcs8','jwk']){const key=await s.importKey(format,await s.exportKey(format,pair.privateKey),{name,hash},true,['decrypt']);console.log('OAEP private',format,hex(await s.decrypt(a,key,encrypted))===hex(data))}
  const aes=await s.generateKey({name:'AES-GCM',length:128},true,['encrypt']);const wrapped=await s.wrapKey('raw',aes,pair.publicKey,a),u=await s.unwrapKey('raw',wrapped,pair.privateKey,a,'AES-GCM',true,['encrypt']);console.log('wrap',hex(await s.exportKey('raw',aes))===hex(await s.exportKey('raw',u)));
  console.log('OAEP errors',await error(()=>s.encrypt(a,pair.privateKey,data)),await error(()=>s.decrypt(a,pair.publicKey,encrypted)),await error(()=>s.decrypt(a,pair.privateKey,new Uint8Array(5))));
 }
 console.log('invalid exponents',await error(()=>s.generateKey({name:'RSA-PSS',hash:'SHA-256',modulusLength:1024,publicExponent:new Uint8Array([1])},true,['sign'])),await error(()=>s.generateKey({name:'RSA-PSS',hash:'SHA-256',modulusLength:1024,publicExponent:new Uint8Array([2])},true,['sign'])));
 if(typeof JAWSM!=='undefined'){
  const k=await s.generateKey({name:'RSA-PSS',hash:'SHA-256',modulusLength:1024,publicExponent:new Uint8Array([1,0,1])},true,['sign','verify']),j=await s.exportKey('jwk',k.publicKey);j.e='AAEAAQ';if(await error(()=>s.importKey('jwk',j,{name:'RSA-PSS',hash:'SHA-256'},true,['verify']))!=='DataError')throw Error('nonminimal JWK integer');
 }
 console.log('validation order',await error(()=>s.generateKey({name:'RSA-PSS',hash:'SHA-256',modulusLength:1024,publicExponent:new Uint8Array([1])},true,[])));
 if(typeof JAWSM!=='undefined'){
  const poison=()=>{throw Error('private policy observed')};for(const name of ['hash','modulusLength','exponent'])Object.defineProperty(Object.prototype,name,{configurable:true,get:poison,set:poison});let safe;
  try{safe=s.generateKey({name:'RSA-PSS',hash:'SHA-256',modulusLength:1024,publicExponent:new Uint8Array([1,0,1])},false,['sign'])}finally{for(const name of ['hash','modulusLength','exponent'])delete Object.prototype[name]}if((await safe).privateKey.algorithm.hash.name!=='SHA-256')throw Error('RSA policy');
 }
 console.log('errors',await error(()=>s.generateKey({name:'RSA-PSS',hash:'SHA-256',modulusLength:1024,publicExponent:new Uint16Array([257])},true,['sign'])),await error(()=>s.importKey('raw',new Uint8Array(16),{name:'RSA-PSS',hash:'SHA-256'},true,['verify'])));
})().catch(e=>{console.log('FAIL',e.name,e.message);throw e});
