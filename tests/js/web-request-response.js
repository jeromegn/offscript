// A host fixture supplies the foreign realm; the CLI and Node skip this block.
if(typeof JAWSM!=='undefined'&&globalThis.__fetchForeignRealm){
 const other=globalThis.__fetchForeignRealm;
 const foreign=new other.Request('https://foreign.test',{method:'POST',body:'foreign'}),local=new Request(foreign);
 if(local.method!=='POST'||!foreign.bodyUsed||!(local.signal instanceof AbortSignal))throw Error('cross-realm Request');
 const response=new other.Response('x',{status:201});
 if(Object.getOwnPropertyDescriptor(Response.prototype,'status').get.call(response)!==201)throw Error('cross-realm Response getter');
 for(const value of [foreign,local,response]){let caught=false;try{structuredClone(value)}catch(e){caught=e.name==='DataCloneError'}if(!caught)throw Error('Fetch clone branding')}
}
// Node-oracle cases.
if(new Request('https://example.test',{integrity:'\ud800'}).integrity.charCodeAt(0)!==55296)throw Error('integrity DOMString');
// Original Request/Response/Body regression; output generated with Node 24.16.0.
(async function(){
const out=(k,v)=>console.log(k,v),err=f=>{try{f();return'none'}catch(e){return e.name}},errAsync=async f=>{try{await f();return'none'}catch(e){return e.name}};
let r=new Response;out('default',[r.type,r.url,r.redirected,r.status,r.statusText,r.ok,r.body,r.bodyUsed].join(':'));out('empty',await r.text()+':'+r.bodyUsed+':'+await r.text());
r=new Response('hello');out('text',r.headers.get('content-type')+':'+r.bodyUsed+':'+await r.text()+':'+r.bodyUsed);out('used',await errAsync(()=>r.bytes())+':'+r.body.locked);
out('utf8',await new Response('\ufeffa\ud800é').text());out('bytes',JSON.stringify([...await new Response('é').bytes()]));
let source=new Uint8Array([1,65,66,2]);r=new Response(new Uint8Array(source.buffer,1,2));source.fill(0);out('snapshot',await r.text());
for(const value of [new Blob(['abc'],{type:'text/plain'}),new URLSearchParams([['a','é b']]),new DataView(new Uint8Array([65,66]).buffer)]){r=new Response(value);out('body init',r.headers.get('content-type')+':'+await r.text())}
r=Response.json({answer:42},{status:201,headers:{x:'y'}});out('json',r.status+':'+r.headers.get('content-type')+':'+(await r.json()).answer);
for(const status of [0,199,600,NaN,-1,204,205,304])out('status '+status,err(()=>new Response('x',{status})));
out('status text',err(()=>new Response('',{statusText:'bad\rtext'})));out('json undefined',err(()=>Response.json(undefined)));out('invalid json',await errAsync(()=>new Response('x').json()));
r=Response.error();out('error',[r.type,r.status,r.ok,r.body,err(()=>r.headers.set('a','b'))].join(':'));
r=Response.redirect('https://example.org/a#x',307);out('redirect',[r.status,r.headers.get('location'),r.body,err(()=>r.headers.append('x','y'))].join(':'));
r=new Response('copy');let clone=r.clone();out('clone',r.bodyUsed+':'+clone.bodyUsed+':'+await r.text()+':'+await clone.text());out('clone used',err(()=>r.clone()));
const stream=new ReadableStream({start(c){c.enqueue(new Uint8Array([65]));c.enqueue(new Uint8Array([66]));c.close()}});r=new Response(stream);clone=r.clone();out('tee',await r.text()+':'+await clone.text());
r=new Response('abc');const reader=r.body.getReader();out('locked',r.bodyUsed+':'+await errAsync(()=>r.text())+':'+err(()=>r.clone()));reader.releaseLock();out('unlocked',await r.text()+':'+r.bodyUsed+':'+r.body.locked);
out('bad chunk',await errAsync(()=>new Response(new ReadableStream({start(c){c.enqueue('bad');c.close()}})).text()));
const reason={why:'stream'};out('stream error',await new Response(new ReadableStream({start(c){c.error(reason)}})).text().catch(e=>e===reason));
const fd=new FormData;fd.append('n\n"','v\rx');fd.append('file',new File([new Uint8Array(1048576).fill(7)],'f".bin',{type:'application/octet-stream',lastModified:123}));const parsed=await new Response(fd).formData();const file=parsed.get('file');const data=await file.bytes();out('multipart',JSON.stringify([parsed.get('n\r\n"'),file.name,file.size,file.type,data[0],data[data.length-1]]));
const form=await new Response('a=1+2&a=%C3%A9&b=%FF',{headers:{'content-type':'application/x-www-form-urlencoded;charset=legacy'}}).formData();out('urlencoded',JSON.stringify([...form]));
let q=new Request('https://example.org/a#x',{method:'post',headers:{x:'y'},body:'abc',credentials:'include',cache:'no-store',redirect:'manual',referrer:'',referrerPolicy:'no-referrer',integrity:'sha256-x',keepalive:true});out('request',[q.url,q.method,q.headers.get('x'),q.mode,q.credentials,q.cache,q.redirect,q.referrer,q.referrerPolicy,q.integrity,q.keepalive,q.duplex,q.destination].join(':'));out('request body',await q.text());
for(const method of ['get','head','patch','DELETE','trace','connect','track','a b','é'])out('method '+method,err(()=>new Request('https://example.org',{method,body:'x'})));
for(const init of [{mode:'navigate'},{mode:'bad'},{cache:'only-if-cached'},{credentials:'bad'},{redirect:'bad'},{referrerPolicy:'bad'},{duplex:'full'},{window:1},{signal:{}}])out('request init',err(()=>new Request('https://example.org',init)));
out('relative',err(()=>new Request('/relative')));out('credentials url',err(()=>new Request('https://u:p@example.org')));
q=new Request('https://example.org',{method:'POST',body:'move'});const moved=new Request(q);out('move',q.bodyUsed+':'+q.body.locked+':'+moved.bodyUsed+':'+await moved.text());
q=new Request('https://example.org',{method:'POST',body:new ReadableStream({start(c){c.enqueue(new Uint8Array([65]));c.close()}}),duplex:'half'});clone=q.clone();out('request tee',await q.text()+':'+await clone.text());
out('duplex required',err(()=>new Request('https://example.org',{method:'POST',body:new ReadableStream})));out('stream keepalive',err(()=>new Request('https://example.org',{method:'POST',body:new ReadableStream,duplex:'half',keepalive:true})));
const ac=new AbortController;q=new Request('https://example.org',{signal:ac.signal});clone=q.clone();ac.abort(reason);out('signal',q.signal!==ac.signal&&q.signal.aborted&&q.signal.reason===reason&&clone.signal!==q.signal&&clone.signal.reason===reason);
const order=[];const arg={toString(){order.push('body');return'abc'}},init={get headers(){order.push('headers');return{}},get status(){order.push('status');return 200}};new Response(arg,init);out('conversion',order.join(','));
if(typeof JAWSM!=='undefined'){
 const native=Function.prototype.toString;for(const C of [Request,Response])for(const target of [C,C.prototype])for(const key of Object.getOwnPropertyNames(target)){const d=Object.getOwnPropertyDescriptor(target,key);for(const f of [d.value,d.get,d.set])if(typeof f==='function'&&!native.call(f).includes('[native code]'))throw Error('not native '+key)}
 const then=Promise.prototype.then,push=Array.prototype.push,iterator=Array.prototype[Symbol.iterator];const rr=new Response('safe');
 try{Promise.prototype.then=function(){throw Error('then')};Array.prototype.push=function(){throw Error('push')};Array.prototype[Symbol.iterator]=function(){throw Error('iterator')};const x=await rr.text();if(x!=='safe')throw Error('wrong text');const y=new Response(new URLSearchParams('a=b'));if(await y.text()!=='a=b')throw Error('params')}finally{Promise.prototype.then=then;Array.prototype.push=push;Array.prototype[Symbol.iterator]=iterator}
}
out('native and primordials',true);
})().catch(e=>{console.log('FAIL',e.name,e.message);throw e});
