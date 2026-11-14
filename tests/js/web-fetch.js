// Original Fetch regression. Node uses its documented custom-dispatcher contract.
(async function(){
'use strict';
const embedded=typeof JAWSM!=='undefined';
function check(value,message){if(!value)throw Error(message)}
async function rejects(action,C){try{await action()}catch(e){return e instanceof C}return false}
function out(name,value){console.log(name,String(value))}
let handler;
function install(f){handler=f;if(embedded)JAWSM.setFetchHandler(f)}
function run(url,init={}){
 if(embedded)return fetch(url,init);
 const dispatcher={dispatch(opts,h){
  let aborted=false,reader,resume;
  h.onConnect(reason=>{aborted=true;if(reader)reader.cancel(reason).catch(()=>{});h.onError(reason)});
  let upload=null;
  if(opts.body){const iterator=opts.body[Symbol.asyncIterator]();upload=new ReadableStream({async pull(c){const r=await iterator.next();if(r.done)c.close();else c.enqueue(r.value)},cancel(r){return iterator.return?.(r)}})}
  const request={method:opts.method,url:new URL(url).href.split('#')[0],headers:opts.headers,body:upload,signal:init.signal,redirect:init.redirect||'follow',cache:init.cache||'default',credentials:init.credentials||'same-origin',mode:init.mode||'cors',referrer:init.referrer??'about:client',referrerPolicy:init.referrerPolicy||'',integrity:init.integrity||'',keepalive:!!init.keepalive,duplex:init.duplex||'half'};
  Promise.resolve().then(()=>handler(request)).then(async r=>{
   if(aborted)return;h.onHeaders(r.status,r.headers||[],()=>{if(resume){const f=resume;resume=undefined;f()}},r.statusText||'');
   const body=r.body;if(body!==null&&body!==undefined){const stream=body instanceof ReadableStream?body:new Blob([body]).stream();reader=stream.getReader();while(!aborted){const part=await reader.read();if(part.done)break;if(h.onData(Buffer.from(part.value.buffer,part.value.byteOffset,part.value.byteLength))===false)await new Promise(f=>resume=f)}}
   if(!aborted)h.onComplete([]);
  }).catch(e=>{if(!aborted)h.onError(e)});return true;
 }};
 return fetch(url,{...init,dispatcher});
}
for(const [url,text,mime] of [
 ['data:,hello%20é','hello é','text/plain;charset=US-ASCII'],
 ['data:;charset=utf-8;base64,w6k=','é','text/plain;charset=utf-8'],
 ['data:text/plain;base64,QQ%3D%3D','A','text/plain'],
 ['data:*/*,star','star','*/*'],
 ['data:TEXT/PLAIN;Foo="A B",x#fragment','x','text/plain;foo="A B"'],
 ['data:bad type,default','default','text/plain;charset=US-ASCII']
]){const r=await fetch(url);check(await r.text()===text,'data bytes');check(r.headers.get('content-type')===mime,'data mime');check(r.type==='basic'&&r.status===200,'data status')}
out('data',true);
let r=await fetch('data:,abc',{method:'HEAD'});out('head',r.body===null&&await r.text()==='');
out('invalid data',await rejects(()=>fetch('data:no-comma'),TypeError)&&await rejects(()=>fetch('data:;base64,%%%'),TypeError));
const blob=new Blob(['abcdef'],{type:'text/plain'}),url=URL.createObjectURL(blob);
r=await fetch(url);const clone=r.clone();check(await r.text()==='abcdef'&&await clone.text()==='abcdef','clone local');
r=await fetch(url,{headers:{range:'bytes=1-3'}});out('range',r.status+':'+r.headers.get('content-range')+':'+await r.text());
check(await rejects(()=>fetch(url,{headers:{range:'bytes=9-'}}),TypeError),'range reject');
r=await fetch(url);URL.revokeObjectURL(url);out('revocation',await r.text()==='abcdef'&&await rejects(()=>fetch(url),TypeError));
const reason={marker:1},pre=new AbortController;pre.abort(reason);
try{await fetch('data:,a',{signal:pre.signal});throw Error('expected abort')}catch(e){check(e===reason,'preabort reason')}
out('preabort',true);
let cancelled;const abortedUpload=new ReadableStream({cancel(r){cancelled=r}});check(await rejects(()=>fetch('https://example.test',{method:'POST',body:abortedUpload,duplex:'half',signal:pre.signal}),Object),'upload abort');if(embedded)check(cancelled===reason,'preaborted upload cancellation');out('upload abort',true);
if(embedded){check(typeof __es.fetch_op==='undefined'&&typeof __es.fetch_register==='undefined','private operator');check(await rejects(()=>fetch('https://example.test'),TypeError),'absent');try{await fetch('https://example.test')}catch(e){check(e.message==='no fetch handler is installed','absent message')}}
out('private and absent',true);
let seen;
install(async req=>{seen=req;return {status:200,statusText:'OK',headers:['content-type','text/plain','x-method',req.method],body:req.body,url:req.url,redirected:false}});
for(const n of[1024,1048576]){r=await run('https://example.test/echo#fragment',{method:'POST',headers:{x:'yes'},body:'x'.repeat(n)});check((await r.text()).length===n,'echo bytes');out('echo',n+':'+r.status+':'+r.headers.get('x-method'));}
if(embedded){check(seen.url==='https://example.test/echo'&&seen.signal instanceof AbortSignal&&seen.body instanceof ReadableStream,'request shape');check(seen.headers.includes('content-length')&&!seen.headers.includes('origin'),'server headers');check(seen.mode==='cors'&&seen.duplex==='half'&&seen.redirect==='follow','modes');}
out('hook record',true);
install(async()=>({status:201,statusText:'Created',headers:['x','yes','set-cookie','secret=1'],body:new Uint8Array([65,66]),url:'https://example.test/final#f',redirected:true}));
r=await run('https://example.test');out('response record',r.status+':'+r.statusText+':'+r.type+':'+await r.text());
if(embedded){check(r.redirected&&r.url==='https://example.test/final'&&r.headers.get('set-cookie')==='secret=1','server response headers');check(await rejects(()=>r.headers.set('x','no'),TypeError),'immutable')}
out('response guards',true);
let settle;install(()=>new Promise(f=>settle=f));const during=new AbortController;const pending=run('https://example.test',{signal:during.signal});await Promise.resolve();await Promise.resolve();during.abort(reason);
try{await pending;throw Error('expected abort')}catch(e){check(e===reason,'during reason')}
if(settle)settle({status:200,body:null});out('during abort',true);
install(async()=>({status:200,body:new Uint8Array([65,66])}));const after=new AbortController;r=await run('https://example.test',{signal:after.signal});after.abort(reason);
try{await r.text();throw Error('expected abort')}catch(e){check(e===reason,'after reason')};out('after abort',r.bodyUsed);
install(async()=>{throw Error('offline')});out('network error',await rejects(()=>run('https://example.test'),TypeError));
install(async()=>({status:200,body:new ReadableStream({start(c){c.enqueue(new Uint8Array([65]));c.enqueue(new Uint8Array([66]));c.close()}})}));
r=await run('https://example.test');const copy=r.clone();out('stream clone',await r.text()+':'+await copy.text());
const c=new AbortController;install(async()=>({status:200,body:new ReadableStream({pull(){}})}));r=await run('https://example.test',{signal:c.signal});const reading=r.body.getReader().read();c.abort(reason);try{await reading;throw Error('expected abort')}catch(e){check(e===reason,'stream abort')};out('stream abort',true);
if(embedded){
 install(async()=>({status:200,body:new ReadableStream({start(c){c.enqueue('bad');c.close()}})}));check(await rejects(async()=>{await(await run('https://example.test')).text()},TypeError),'bad chunk');
 install(async()=>({status:302,headers:['location','https://example.test/next'],body:null}));r=await run('https://example.test',{redirect:'manual'});check(r.type==='basic'&&r.status===302&&r.body===null,'manual');check(await rejects(()=>run('https://example.test',{redirect:'error'}),TypeError),'redirect error');
 check(await rejects(()=>run('https://example.test:25'),TypeError),'bad port');check((await run('https://example.test',{method:'POST',body:'x'.repeat(65537),keepalive:true})).status===302,'server keepalive');
 const reentrant=new AbortController;install(()=>({get status(){reentrant.abort(reason);return 200},body:null}));try{await run('https://example.test',{signal:reentrant.signal});throw Error('expected abort')}catch(e){check(e===reason,'reentrant result abort')}
 let uploadCancelled;install(async req=>{const rd=req.body.getReader();await rd.read();return{status:200,body:null}});const uploading=new AbortController;const flight=run('https://example.test',{method:'POST',duplex:'half',signal:uploading.signal,body:new ReadableStream({pull(){return new Promise(()=>{})},cancel(r){uploadCancelled=r}})});uploading.abort(reason);try{await flight;throw Error('expected abort')}catch(e){check(e===reason&&uploadCancelled===reason,'locked upload abort')}
 install(()=>new Promise(()=>{}));const qa=new AbortController,qb=new AbortController;const quotaFlight=run('https://example.test',{method:'POST',body:'x'.repeat(40000),keepalive:true,signal:qa.signal}),otherFlight=run('https://example.test',{method:'POST',body:'x'.repeat(40000),keepalive:true,signal:qb.signal});qa.abort(reason);qb.abort(reason);for(const p of[quotaFlight,otherFlight])try{await p}catch(e){check(e===reason,'keepalive abort')}
 install(async()=>({status:200,body:new Uint8Array([65])}));for(let i=0;i<4;i++)await run('https://example.test',{method:'POST',body:'x'.repeat(40000),keepalive:true});
 const returned=new Uint8Array([65,66]);install(async()=>({status:200,body:returned}));r=await run('https://example.test');returned[0]=90;check(await r.text()==='AB','response snapshot');
 const oldThen=Promise.prototype.then,oldPush=Array.prototype.push,oldIterator=Array.prototype[Symbol.iterator];
 install(async req=>({status:200,body:req.body}));try{Promise.prototype.then=function(){throw Error('replaced then')};Array.prototype.push=function(){throw Error('replaced push')};Array.prototype[Symbol.iterator]=function(){throw Error('replaced iterator')};r=await run('https://example.test',{method:'POST',body:'intrinsics'});check(await r.text()==='intrinsics','captured fetch intrinsics')}finally{Promise.prototype.then=oldThen;Array.prototype.push=oldPush;Array.prototype[Symbol.iterator]=oldIterator}
 JAWSM.setFetchHandler(undefined);
}
out('transport validation',true);out('reentrant abort and intrinsics',true);
for(const f of(embedded?[fetch,JAWSM.setFetchHandler]:[]))check(Function.prototype.toString.call(f).includes('[native code]'),'native source');out('native source',true);
})().catch(e=>{console.log('FAIL',e.name,e.message);throw e});
