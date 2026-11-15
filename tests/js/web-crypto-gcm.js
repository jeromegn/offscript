// Runtime nonce dispatch and every Web Crypto GCM tag size, from library operations.
(async()=>{
 const s=crypto.subtle,engine=typeof JAWSM!=='undefined';
 const hex=b=>Array.from(new Uint8Array(b),x=>x.toString(16).padStart(2,'0')).join('');
 const message=new Uint8Array(33);for(let i=0;i<message.length;i++)message[i]=i;
 const aad=new Uint8Array([0,255,1,128]);let checked=0;
 for(const length of [128,192,256]){
  const raw=new Uint8Array(length/8);for(let i=0;i<raw.length;i++)raw[i]=i;
  const key=await s.importKey('raw',raw,'AES-GCM',false,['encrypt','decrypt']);
  for(let n=1;n<=32;n++){
   if(!engine&&n<12)continue;const iv=new Uint8Array(n);for(let i=0;i<n;i++)iv[i]=i;
   const full=new Uint8Array(await s.encrypt({name:'AES-GCM',iv,additionalData:aad},key,message));
   for(const tagLength of [32,64,96,104,112,120,128]){
    const a={name:'AES-GCM',iv,additionalData:aad,tagLength};const c=await s.encrypt(a,key,message);
    if(hex(c)!==hex(full.slice(0,message.length+tagLength/8)))throw Error('tag prefix');
    if(hex(await s.decrypt(a,key,c))!==hex(message))throw Error('roundtrip');
    const bad=new Uint8Array(c);bad[bad.length-1]^=1;let rejected=false;
    try{await s.decrypt(a,key,bad)}catch(e){rejected=e.name==='OperationError'}if(!rejected)throw Error('forged tag');
    if(n>=12)checked++;
   }
   if(n===12||n===16||n===32)console.log('vector',length,n,hex(full));
  }
 }
 console.log('checked',checked);
 if(engine){const key=await s.importKey('raw',new Uint8Array(16),'AES-GCM',false,['encrypt','decrypt']);for(const n of [0,33,64,128]){let rejected=false;try{await s.encrypt({name:'AES-GCM',iv:new Uint8Array(n)},key,message)}catch(e){rejected=e.name==='OperationError'}if(!rejected)throw Error('IV limit')}}
})().catch(e=>{console.log('FAIL',e.name,e.message);throw e});
