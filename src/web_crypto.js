// Original WebCrypto normalization and key-policy state machines. Compiled
// into the shared runtime. Only captured intrinsics are used internally.
__es.crypto_register(function(op){
'use strict';
 const prim=op(15,undefined,undefined);
 const string=prim[0],number=prim[1],call0=prim[2],index=prim[3];
 const newPromise=prim[4];
 const create=prim[5],floor=prim[6],finite=prim[7],iterator=prim[8];
 function object(v){return v!==null&&(typeof v==='object'||typeof v==='function')}
 const names=['','SHA-1','SHA-256','SHA-384','SHA-512','HMAC','AES-GCM','AES-CBC','AES-CTR','AES-KW','HKDF','PBKDF2','ECDSA','ECDH','Ed25519','X25519','RSASSA-PKCS1-v1_5','RSA-PSS','RSA-OAEP'];
 const recognized=['encrypt','decrypt','sign','verify','deriveKey','deriveBits','wrapKey','unwrapKey'];
 const rsaRS=['','RS1','RS256','RS384','RS512'],rsaPS=['','PS1','PS256','PS384','PS512'],rsaOAEP=['','RSA-OAEP','RSA-OAEP-256','RSA-OAEP-384','RSA-OAEP-512'];
 const materialFields=['alg','crv','d','dp','dq','e','kty','n','p','q','qi','x','y'];
 const formats=['raw','spki','pkcs8','jwk'],hmacNames=['','HS1','HS256','HS384','HS512'];
 const required=[2,3,4,3,5,2,3,3,2,5,4,7];
 const digestSizes=[0,20,32,48,64],aesNames=['','','','','','','GCM','CBC','CTR','KW'];
 const hmacUsages=['sign','verify'],aesUsages=['encrypt','decrypt','wrapKey','unwrapKey'],kwUsages=['wrapKey','unwrapKey'],deriveUsages=['deriveKey','deriveBits'];
 const simple=[];for(let id=1;id<names.length;id++){const a=create(null);a.id=id;a.name=names[id];index(simple,id,a)}

 function equal(a,b){for(let i=0;i<a.length;i++)if(a[i]===b)return true;return false}
 function add(a,v){index(a,a.length,v)}
 function identifier(v){return object(v)?v:string(v)}
 function enumValue(v,values){v=string(v);if(!equal(values,v))op(9,0,undefined);return v}
 function jsonString(v){
  if(!object(v))return string(v);
  if(!op(19,v,undefined)){if(op(20,v,'toString')!==undefined)op(9,0,undefined);return '[object Object]'}
  let out='';for(let i=0;i<v.length;i++){if(i)out+=',';const x=v[i];if(x!==null&&x!==undefined)out+=jsonString(x)}return out;
 }
 function sequence(v,convert,internal){
  if(internal){if(!op(19,v,undefined))op(9,0,undefined);const values=[];for(let i=0;i<v.length;i++)add(values,convert(v[i],true));return values}
  if(!object(v))op(9,0,undefined);const method=v[iterator];if(typeof method!=='function')op(9,0,undefined);
  const it=call0(method,v);if(!object(it))op(9,0,undefined);const next=it.next;if(typeof next!=='function')op(9,0,undefined);const out=[];
  for(;;){const step=call0(next,it);if(!object(step))op(9,0,undefined);if(step.done)return out;
   const value=step.value;let converted;try{converted=convert===undefined?enumValue(value,recognized):convert(value)}catch(e){try{const close=it.return;if(close!==undefined&&close!==null)call0(close,it)}catch(_){}throw e}add(out,converted);
  }
 }
 function checkUsages(v,allowed){for(let i=0;i<v.length;i++)if(!equal(allowed,v[i]))op(9,31,undefined)}
 function uint(v,bits){v=number(v);if(!finite(v))op(9,0,undefined);v=v<0?-floor(-v):floor(v);if(v<0||v>(bits===8?255:bits===16?65535:4294967295))op(9,0,undefined);return v}
 function algorithmParams(v,operation){
  let source=object(v)?v:undefined;let n=source===undefined?v:source.name;if(n===undefined)op(9,0,undefined);const id=op(10,string(n),undefined);
  if(id===0)op(9,28,undefined);
  if(operation==='digest'?id>4:operation==='sign'||operation==='verify'?id!==5&&id!==12&&id!==14&&id!==16&&id!==17:operation==='encrypt'||operation==='decrypt'?(id<6||id>8)&&id!==18:operation==='wrapKey'||operation==='unwrapKey'?id!==9:operation==='deriveBits'?id!==10&&id!==11&&id!==13&&id!==15:operation==='importKey'?id<5||id>18:operation==='get key length'?id<5||id>11:id<5||id===10||id===11||id>18)op(9,28,undefined);
  // Convert the registered dictionary after identifying its operation.
  n=source===undefined?v:source.name;if(n===undefined)op(9,0,undefined);string(n);
  const needs=id===5&&(operation==='generateKey'||operation==='importKey'||operation==='get key length')||id>=6&&id<=9&&(operation==='generateKey'||operation==='get key length'||operation==='encrypt'||operation==='decrypt')||(id===10||id===11)&&operation==='deriveBits'||id>=12&&id<=13&&(operation==='generateKey'||operation==='importKey'||operation==='sign'||operation==='verify'||operation==='deriveBits')||id===15&&operation==='deriveBits'||id>=16&&(operation==='generateKey'||operation==='importKey')||id===17&&(operation==='sign'||operation==='verify')||id===18&&source!==undefined&&(operation==='encrypt'||operation==='decrypt');
  if(!needs)return simple[id];
  if(source===undefined)op(9,0,undefined);
  const a=create(null);a.id=id;a.name=names[id];a.hash=undefined;a.length=undefined;
  if(id===5&&(operation==='generateKey'||operation==='importKey'||operation==='get key length')){
   const h=source.hash;if(h===undefined)op(9,0,undefined);a.hash=identifier(h);
   const length=source.length;if(length!==undefined)a.length=uint(length,32);
   a.hash=algorithmParams(a.hash,'digest');
  }
  if(id>=6&&id<=9&&(operation==='generateKey'||operation==='get key length')){const length=source.length;if(length===undefined)op(9,0,undefined);a.length=uint(length,16)}
  if(id===6&&(operation==='encrypt'||operation==='decrypt')){
   let aad=source.additionalData;if(aad!==undefined)op(14,aad,undefined);const iv=source.iv;if(iv===undefined)op(9,0,undefined);op(14,iv,undefined);
   let tag=source.tagLength;if(tag!==undefined)tag=uint(tag,8);else tag=128;
   a.iv=op(1,iv,undefined);a.aad=aad===undefined?undefined:op(1,aad,undefined);a.param=tag;
  }
  if(id===7&&(operation==='encrypt'||operation==='decrypt')){const iv=source.iv;if(iv===undefined)op(9,0,undefined);op(14,iv,undefined);a.iv=op(1,iv,undefined)}
  if(id===8&&(operation==='encrypt'||operation==='decrypt')){const counter=source.counter;if(counter===undefined)op(9,0,undefined);op(14,counter,undefined);const length=source.length;if(length===undefined)op(9,0,undefined);a.param=uint(length,8);a.iv=op(1,counter,undefined)}
  if((id===10||id===11)&&operation==='deriveBits'){
   let hash=source.hash;if(hash===undefined)op(9,0,undefined);hash=identifier(hash);
   let info;if(id===10){info=source.info;if(info===undefined)op(9,0,undefined);op(14,info,undefined)}
   else {const iterations=source.iterations;if(iterations===undefined)op(9,0,undefined);a.param=uint(iterations,32)}
   const salt=source.salt;if(salt===undefined)op(9,0,undefined);op(14,salt,undefined);
   a.hash=algorithmParams(hash,'digest');a.salt=op(1,salt,undefined);if(id===10)a.info=op(1,info,undefined);
  }
  if(id>=12&&id<=13&&(operation==='generateKey'||operation==='importKey')){const curve=source.namedCurve;if(curve===undefined)op(9,0,undefined);a.namedCurve=string(curve)}
  if(id===12&&(operation==='sign'||operation==='verify')){const hash=source.hash;if(hash===undefined)op(9,0,undefined);a.hash=algorithmParams(identifier(hash),'digest')}
  if((id===13||id===15)&&operation==='deriveBits'){const pub=source.public;if(pub===undefined)op(9,0,undefined);op(5,pub,undefined);a.public=pub}
  if(id>=16&&(operation==='generateKey'||operation==='importKey')){
   let exponent;if(operation==='generateKey'){const length=source.modulusLength;if(length===undefined)op(9,0,undefined);a.modulusLength=uint(length,32);exponent=source.publicExponent;if(exponent===undefined)op(9,0,undefined);op(37,exponent,undefined)}
   let hash=source.hash;if(hash===undefined)op(9,0,undefined);hash=identifier(hash);if(exponent!==undefined)a.exponent=op(1,exponent,undefined);a.hash=algorithmParams(hash,'digest');
  }
  if(id===17&&(operation==='sign'||operation==='verify')){const salt=source.saltLength;if(salt===undefined)op(9,0,undefined);a.param=uint(salt,32)}
  if(id===18&&(operation==='encrypt'||operation==='decrypt')){const label=source.label;if(label!==undefined){op(14,label,undefined);a.iv=op(1,label,undefined)}}
  return a;
 }
 function jwk(source,internal){
  if(source===null||source===undefined)source=create(null);else if(!object(source))op(9,0,undefined);
  const out=create(null);
  // Web IDL dictionary conversion reads members in lexicographic order.
  const fields=['alg','crv','d','dp','dq','e','ext','k','key_ops','kty','n','oth','p','q','qi','use','x','y'];
  for(let i=0;i<fields.length;i++){const name=fields[i],v=internal?op(20,source,name):source[name];if(v===undefined)continue;
   if(name==='ext')out.ext=!!v;
   else if(name==='key_ops')out.key_ops=sequence(v,internal?jsonString:string,internal);
   else if(name==='oth')out.oth=sequence(v,function(r){if(!object(r))op(9,0,undefined);const o=create(null);for(let j=0;j<3;j++){const k=['d','r','t'][j],x=internal?op(20,r,k):r[k];if(x!==undefined)o[k]=internal?jsonString(x):string(x)}return o},internal);
   else out[name]=internal?jsonString(v):string(v);
  }return out;
 }
 function checkJwk(j,extract,u,alg,use){
  if((alg==='EC'||alg==='OKP'||alg==='RSA'?j.kty!==alg:j.kty!=='oct'||j.k===undefined))op(9,30,undefined);
  if(alg!=='EC'&&alg!=='OKP'&&alg!=='RSA'&&j.alg!==undefined&&j.alg!==alg)op(9,30,undefined);
  if(u.length&&j.use!==undefined&&j.use!==use)op(9,30,undefined);
  if(j.key_ops!==undefined){for(let i=0;i<j.key_ops.length;i++){for(let k=0;k<i;k++)if(j.key_ops[i]===j.key_ops[k])op(9,30,undefined)}for(let i=0;i<u.length;i++)if(!equal(j.key_ops,u[i]))op(9,30,undefined)}
  if(j.ext===false&&extract)op(9,30,undefined);
 }
 function keyAlgorithm(s){return s.id>=16?{name:s.name,modulusLength:s.modulusLength,publicExponent:op(36,s.exponent,undefined),hash:{name:names[s.hash]}}:s.id>=14?{name:s.name}:s.id>=12?{name:s.name,namedCurve:s.namedCurve}:s.id>=10?{name:s.name}:s.id===5?{name:s.name,hash:{name:names[s.hash]},length:s.length}:{name:s.name,length:s.length}}
 function makeKey(a,extract,u,data,mode,length){
  const normalized=[];for(let i=0;i<recognized.length;i++)if(equal(u,recognized[i]))add(normalized,recognized[i]);
  const publicUsages=[];for(let i=0;i<normalized.length;i++)add(publicUsages,normalized[i]);
  const hash=a.id===5?a.hash.id:0,state=op(21,{name:a.name,id:a.id,hash:hash,length:length,extractable:extract,usages:normalized,type:'secret'},undefined);
  return op(4,['secret',extract,keyAlgorithm(state),publicUsages,state,mode,length,hash+(extract?256:0)+a.id*65536],data);
 }
 function allowed(id){return id===12||id===14||id===16||id===17?hmacUsages:id===18?aesUsages:id>=10?deriveUsages:id===5?hmacUsages:id===9?kwUsages:aesUsages}
 function accessible(s,a,usage){if(s.name!==a.name||!equal(s.usages,usage))op(9,29,undefined)}
 function jwkAlg(id,hash,length){return id===5?hmacNames[hash]:'A'+length+aesNames[id]}
 function importKey(format,data,a,extract,u){
  if(a.id>=12)return importEC(format,data,a,extract,u);
  if(a.id>=10){if(format!=='raw')op(9,28,undefined);checkUsages(u,allowed(a.id));if(extract||u.length===0)op(9,31,undefined);return makeKey(a,false,u,data,0,op(2,data,undefined)*8)}
  if(a.length===0)op(9,30,undefined);checkUsages(u,allowed(a.id));
  let j;if(format==='jwk'){j=data;if(j.k===undefined)op(9,30,undefined);data=op(11,j.k,undefined)}
  else if(format!=='raw')op(9,28,undefined);
  let length=op(2,data,undefined)*8;if(length===0)op(9,30,undefined);
  if(a.id===5){if(a.length!==undefined){if(a.length>length||a.length<=length-8)op(9,30,undefined);length=a.length}}
  else if(length!==128&&length!==192&&length!==256)op(9,30,undefined);
  if(j!==undefined)checkJwk(j,extract,u,jwkAlg(a.id,a.id===5?a.hash.id:0,length),a.id===5?'sig':'enc');
  if(u.length===0)op(9,31,undefined);return makeKey(a,extract,u,data,0,length);
 }
 function exportKey(format,value){const s=op(5,value,undefined);if(s.id>=10&&s.id<=11)op(9,28,undefined);if(!s.extractable)op(9,29,undefined);
  if(s.id>=12){const raw=op(33,value,formatID(format));if(format!=='jwk')return raw;const j=op(18,raw,undefined),u=[];for(let i=0;i<s.usages.length;i++)add(u,s.usages[i]);if(s.id>=16){const alg=s.id===16?rsaRS[s.hash]:s.id===17?rsaPS[s.hash]:rsaOAEP[s.hash];return s.type==='private'?{alg, d:j.d,dp:j.dp,dq:j.dq,e:j.e,ext:s.extractable,key_ops:u,kty:j.kty,n:j.n,p:j.p,q:j.q,qi:j.qi}:{alg,e:j.e,ext:s.extractable,key_ops:u,kty:j.kty,n:j.n};}if(s.id===14)return s.type==='private'?{alg:'Ed25519',crv:j.crv,d:j.d,ext:s.extractable,key_ops:u,kty:j.kty,x:j.x}:{alg:'Ed25519',crv:j.crv,ext:s.extractable,key_ops:u,kty:j.kty,x:j.x};if(s.id===15)return s.type==='private'?{crv:j.crv,d:j.d,ext:s.extractable,key_ops:u,kty:j.kty,x:j.x}:{crv:j.crv,ext:s.extractable,key_ops:u,kty:j.kty,x:j.x};return s.type==='private'?{crv:j.crv,d:j.d,ext:s.extractable,key_ops:u,kty:j.kty,x:j.x,y:j.y}:{crv:j.crv,ext:s.extractable,key_ops:u,kty:j.kty,x:j.x,y:j.y}}
  if(format!=='raw'&&format!=='jwk')op(9,28,undefined);
  const raw=op(6,value,floor((s.length+7)/8));if(format==='raw')return raw;
  const u=[];for(let i=0;i<s.usages.length;i++)add(u,s.usages[i]);
  return {alg:jwkAlg(s.id,s.hash,s.length),ext:s.extractable,k:op(12,raw,undefined),key_ops:u,kty:'oct'};
 }
 function formatID(f){for(let i=0;i<formats.length;i++)if(f===formats[i])return i;op(9,28,undefined)}
 function curveID(a){if(a.id>=14)return 0;if(a.namedCurve==='P-256')return 1;if(a.namedCurve==='P-384')return 2;if(a.namedCurve==='P-521')return 3;op(9,28,undefined)}
 function makeEC(a,extract,u,handle,type,meta){const normalized=[],publicUsages=[];for(let i=0;i<recognized.length;i++)if(equal(u,recognized[i])){add(normalized,recognized[i]);add(publicUsages,recognized[i])}const state=op(21,{name:a.name,id:a.id,namedCurve:a.namedCurve,extractable:extract,usages:normalized,type:type},undefined);if(a.id>=16){state.modulusLength=meta[2];state.exponent=meta[3];state.hash=a.hash.id;}return op(4,[type,extract,keyAlgorithm(state),publicUsages,state,-1,0,0],handle)}
 function generateEC(a,extract,u){const curve=curveID(a);const priv=[],pub=[];for(let i=0;i<u.length;i++){if(u[i]==='verify'||a.id===18&&(u[i]==='encrypt'||u[i]==='wrapKey'))add(pub,u[i]);else add(priv,u[i])}const handles=op(30,[1,a.id*65536+curve*512+(extract?256:0)+(a.id>=16?a.hash.id:0),a.id>=16?a.modulusLength:0,a.id>=16?a.exponent:undefined],undefined);if(priv.length===0)op(9,31,undefined);return {publicKey:makeEC(a,true,pub,handles[1],'public',handles),privateKey:makeEC(a,extract,priv,handles[0],'private',handles)}}
 function importEC(format,data,a,extract,u){const curve=curveID(a);if(a.id>=16&&format==='raw')op(9,28,undefined);let privateKey=format==='pkcs8';if(format==='jwk')privateKey=data.d!==undefined;
  const signing=a.id===12||a.id===14||a.id===16||a.id===17;checkUsages(u,signing?(privateKey?['sign']:['verify']):a.id===18?(privateKey?['decrypt','unwrapKey']:['encrypt','wrapKey']):privateKey?deriveUsages:[]);
  if(format==='jwk'){checkJwk(data,extract,u,a.id>=16?'RSA':a.id>=14?'OKP':'EC',signing?'sig':'enc');if(a.id>=16){if(data.oth!==undefined)op(9,30,undefined);const alg=a.id===16?rsaRS[a.hash.id]:a.id===17?rsaPS[a.hash.id]:rsaOAEP[a.hash.id];if(data.alg!==undefined&&data.alg!==alg)op(9,30,undefined)}const material=create(null);for(let i=0;i<materialFields.length;i++){const name=materialFields[i];if(data[name]!==undefined)material[name]=data[name]}data=op(17,material,0)}
  const handles=op(30,[0,a.id*65536+curve*512+(extract?256:0)+(a.id>=16?a.hash.id:0),formatID(format),data],undefined);if(privateKey&&u.length===0)op(9,31,undefined);return makeEC(a,extract,u,handles[0],privateKey?'private':'public',handles)}

 function cipher(a,key,data,decrypt){if(a.id===18){const s=op(5,key,undefined);if(s.type!==(decrypt?'private':'public'))op(9,29,undefined);return op(16,key,[18,data,a.iv,undefined,0,decrypt?1:0,floor((s.modulusLength+7)/8),s.hash])}return op(16,key,[a.id,data,a.iv,a.aad,a.param,decrypt?1:0])}
 function keyLength(a){if(a.id>=10)return null;let n=a.length;if(a.id===5){if(n===undefined)n=a.hash.id<3?512:1024;if(n===0)op(9,0,undefined)}else if(n!==128&&n!==192&&n!==256)op(9,3,undefined);return n}
 function derive(a,key,bits){if(a.id===13||a.id===15){const peer=op(5,a.public,undefined),s=op(5,key,undefined);if(s.type!=='private'||peer.type!=='public'||peer.name!==s.name||peer.namedCurve!==s.namedCurve)op(9,29,undefined);return op(34,key,[a.public,bits])}if(bits===null||bits%8!==0||a.id===10&&bits>digestSizes[a.hash.id]*2040)op(9,3,undefined);return op(16,key,[a.id,a.salt,a.info,undefined,a.param,0,bits/8,a.hash.id])}
 function run(kind,self,argc,a,b,c,d,e,f,g){const p=newPromise();try{
  op(0,self,undefined);if(argc<required[kind])op(9,0,undefined);let result;
  if(kind===0){a=identifier(a);op(14,b,undefined);a=algorithmParams(a,'digest');b=op(1,b,undefined);result=op(3,a.id,b)}
  else if(kind===1||kind===2){a=identifier(a);const s=op(5,b,undefined);op(14,c,undefined);if(kind===2)op(14,d,undefined);a=algorithmParams(a,kind===1?'sign':'verify');c=op(1,c,undefined);if(kind===2)d=op(1,d,undefined);accessible(s,a,kind===1?'sign':'verify');if(a.id>=16){if(s.type!==(kind===1?'private':'public'))op(9,29,undefined);result=op(38,b,[kind===1?c:d,kind===1?undefined:c,a.id===17?a.param:0,kind===2?1:0])}else if(a.id===12||a.id===14){if(s.type!==(kind===1?'private':'public'))op(9,29,undefined);result=kind===1?op(31,b,[c,undefined,a.id===14?0:a.hash.id]):op(32,b,[d,c,a.id===14?0:a.hash.id])}else result=kind===1?op(7,b,c):op(8,b,[d,c])}
  else if(kind===3){a=identifier(a);b=!!b;c=sequence(c,undefined);a=algorithmParams(a,'generateKey');checkUsages(c,allowed(a.id));if(a.id>=12){result=generateEC(a,b,c)}else {let length=a.length;if(a.id===5){if(length===undefined)length=a.hash.id<3?512:1024;if(length===0)op(9,3,undefined)}else if(length!==128&&length!==192&&length!==256)op(9,3,undefined);result=makeKey(a,b,c,undefined,1,length);if(c.length===0)op(9,31,undefined)}}
  else if(kind===4){a=enumValue(a,formats);if(a==='jwk')b=jwk(b);else op(14,b,undefined);c=identifier(c);d=!!d;e=sequence(e,undefined);c=algorithmParams(c,'importKey');if(a!=='jwk')b=op(1,b,undefined);result=importKey(a,b,c,d,e)}
  else if(kind===5){a=enumValue(a,formats);op(5,b,undefined);result=exportKey(a,b)}
  else if(kind===6||kind===7){a=identifier(a);const s=op(5,b,undefined);op(14,c,undefined);a=algorithmParams(a,kind===6?'encrypt':'decrypt');c=op(1,c,undefined);accessible(s,a,kind===6?'encrypt':'decrypt');result=cipher(a,b,c,kind===7)}
  else if(kind===8){a=identifier(a);const s=op(5,b,undefined);c=c===undefined||c===null?null:uint(c,32);a=algorithmParams(a,'deriveBits');accessible(s,a,'deriveBits');result=derive(a,b,c)}
  else if(kind===9){a=identifier(a);const s=op(5,b,undefined);c=identifier(c);d=!!d;e=sequence(e,undefined);a=algorithmParams(a,'deriveBits');const imported=algorithmParams(c,'importKey'),length=algorithmParams(c,'get key length');accessible(s,a,'deriveKey');const bits=keyLength(length),bytes=derive(a,b,bits);result=importKey('raw',bytes,imported,d,e)}
  else if(kind===10){a=enumValue(a,formats);op(5,b,undefined);const s=op(5,c,undefined);d=identifier(d);try{d=algorithmParams(d,'wrapKey')}catch(error){d=algorithmParams(d,'encrypt')}accessible(s,d,'wrapKey');let bytes=exportKey(a,b);if(a==='jwk')bytes=op(17,bytes,d.id===9?1:0);result=cipher(d,c,bytes,false)}
  else if(kind===11){a=enumValue(a,formats);op(14,b,undefined);const s=op(5,c,undefined);d=identifier(d);e=identifier(e);f=!!f;g=sequence(g,undefined);b=op(1,b,undefined);try{d=algorithmParams(d,'unwrapKey')}catch(error){d=algorithmParams(d,'decrypt')}e=algorithmParams(e,'importKey');accessible(s,d,'unwrapKey');let bytes=cipher(d,c,b,true);if(a==='jwk'){try{bytes=jwk(op(18,bytes,undefined),true)}catch(error){op(9,30,undefined)}}result=importKey(a,bytes,e,f,g)}
  else {op(9,28,undefined)}
  op(24,p,result);
 }catch(e){op(25,p,e)}return p}
 function cloneKey(value){const s=op(5,value,undefined),u=[],visible=[];for(let i=0;i<s.usages.length;i++){add(u,s.usages[i]);add(visible,s.usages[i])}return [keyAlgorithm(s),visible,op(21,{name:s.name,id:s.id,hash:s.hash,length:s.length,extractable:s.extractable,usages:u,type:s.type,namedCurve:s.namedCurve,modulusLength:s.modulusLength,exponent:s.exponent},undefined)]}
 return [run,cloneKey];
});
