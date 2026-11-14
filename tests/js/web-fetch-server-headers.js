const out=(k,v)=>console.log(k,JSON.stringify(v));
function request(k,init){try{const r=new Request('https://example.com/path#frag',init);out(k,[r.method,r.mode,r.credentials,r.cache,r.referrer,r.referrerPolicy,r.duplex,[...r.headers]])}catch(e){out(k,e.name)}}
const names=['Cookie','Cookie2','Host','User-Agent','Referer','Content-Length','Origin','Connection','Proxy-X','Sec-X','Set-Cookie','Set-Cookie2','X-HTTP-Method','X-Method-Override','X-HTTP-Method-Override'];
for(const name of names)request('header '+name,{headers:{[name]:name==='Content-Length'?'0':name.startsWith('X-')?'CONNECT':'value'}});
for(const mode of ['cors','same-origin','no-cors','navigate','bad'])request('mode '+mode,{mode,headers:{'content-type':'application/json',cookie:'a=1','x-custom':'x',range:'bytes=0-2'},method:'PATCH'});
for(const credentials of ['omit','same-origin','include','bad'])request('credentials '+credentials,{credentials});
for(const referrer of ['','about:client','https://other.test/x#f','https://u:p@other.test/x','data:,x','/relative'])request('referrer '+referrer,{referrer});
for(const init of [{cache:'only-if-cached'},{cache:'only-if-cached',mode:'same-origin'},{method:'GET',body:'x'},{method:'HEAD',body:'x'},{method:'CONNECT'},{method:'TRACE'},{method:'TRACK'},{method:'POST',body:new ReadableStream()},{method:'POST',body:new ReadableStream(),duplex:'half'},{method:'POST',body:new ReadableStream(),duplex:'half',mode:'no-cors'}])request('constraint '+Object.keys(init).map(k=>k+':'+(typeof init[k]==='object'?'stream':init[k])).join(','),init);
for(const [name,r] of [['normal',new Response('x',{headers:{'set-cookie':'a=1'}})],['json',Response.json({},{headers:{'set-cookie':'z=1'}})],['error',Response.error()],['redirect',Response.redirect('https://other.test/')]]){let mut;try{r.headers.append('set-cookie','c=3');mut='ok'}catch(e){mut=e.name}let clone=r.clone();let cm;try{clone.headers.set('cookie','x');cm='ok'}catch(e){cm=e.name}out('response '+name,[r.type,r.url,r.status,mut,r.headers.get('set-cookie'),r.headers.getSetCookie(),cm,[...clone.headers]])}
const serverEmbedded=typeof JAWSM!=='undefined';
function verify(value,message){if(!value)throw Error(message)}
const cookieHeaders=new Headers([['Set-Cookie','a=1; Expires=Wed, 01 Jan 2030 00:00:00 GMT'],['set-cookie','b=2']]);
for(const C of [Request,Response]){
 const original=C===Request?new Request('https://example.com/',{headers:cookieHeaders}):new Response('x',{headers:cookieHeaders});
 const copied=original.clone();copied.headers.append('set-cookie','c=3');out('clone cookies '+C.name,[original.headers.getSetCookie(),copied.headers.getSetCookie(),copied.headers.get('set-cookie')]);
 copied.headers.set('set-cookie','z=9');out('set cookies '+C.name,[copied.headers.getSetCookie(),original.headers.getSetCookie()]);
 copied.headers.delete('set-cookie');out('delete cookies '+C.name,[copied.headers.getSetCookie(),original.headers.getSetCookie()]);
}
for(const value of[Response.error(),Response.error().clone(),Response.redirect('https://example.com'),Response.redirect('https://example.com').clone()])for(const method of['append','set','delete']){let caught=false;try{value.headers[method]('set-cookie','x=1')}catch(e){caught=e instanceof TypeError}verify(caught,'immutable '+method)}
out('all immutable mutations',true);
request('no-cors unsafe values',{mode:'no-cors',headers:{accept:'x'.repeat(129),'accept-language':'@','content-language':'@'}});
for(const referrerPolicy of['','no-referrer','no-referrer-when-downgrade','origin','origin-when-cross-origin','same-origin','strict-origin','strict-origin-when-cross-origin','unsafe-url','bad'])request('policy '+referrerPolicy,{referrerPolicy});
let userinfo;try{new Request('https://u:p@example.com');userinfo='accepted'}catch(e){userinfo=e.name}out('URL userinfo',userinfo);
const cookieJoin=new Headers([['cookie','a=1'],['cookie','b=2']]);verify(cookieJoin.get('cookie')===(serverEmbedded?'a=1, b=2':'a=1; b=2'),'documented Cookie joining difference');out('cookie joining documented',true);
const noCors=new Request('https://example.com/',{mode:'no-cors',method:'POST',headers:[['content-type','application/json'],['cookie','a=1'],['x-private','x'],['range','bytes=0-3']]});
noCors.headers.append('x-private','y');out('no-cors headers',[...noCors.headers]);out('no-cors clone',[...noCors.clone().headers]);
for(const [name,value]of[['bad name','x'],['ok','x\ny'],['ok','\0'],['ok','𝄞'],['é','x']]){let result='accepted';try{new Request('https://example.com',{headers:{[name]:value}})}catch(e){result=e.name}out('syntax '+JSON.stringify(name),result)}
(async function(){
 let seen;let status=200,follow=false;
 const responseHeaders=['set-cookie','a=1; Expires=Wed, 01 Jan 2030 00:00:00 GMT','x-exposed','yes','set-cookie','b=2','set-cookie2','legacy=3','location','https://example.com/next'];
 if(serverEmbedded)JAWSM.setFetchHandler(async record=>{seen=record;return{status:follow?200:status,statusText:'OK',headers:responseHeaders,body:new Uint8Array([65,66]),url:follow?'https://example.com/final#fragment':record.url,redirected:follow}});
 const dispatcher={dispatch(opts,h){seen={method:opts.method,url:'https://example.com/path',headers:opts.headers};h.onConnect(()=>{});const code=follow?(opts.path==='/path'?302:200):status;const hs=follow?responseHeaders.map((v,i)=>i>0&&responseHeaders[i-1]==='location'?'https://example.com/final#fragment':v):responseHeaders;h.onHeaders(code,hs,()=>{},'OK');h.onData(Buffer.from('AB'));h.onComplete([]);return true}};
 async function send(init){return fetch('https://example.com/path#fragment',serverEmbedded?init:{...init,dispatcher})}
 const sent=[['Cookie','a=1'],['Host','custom.test'],['User-Agent','custom-agent'],['Referer','https://explicit.test/'],['Content-Length','0'],['Origin','https://explicit.test/'],['X-HTTP-Method-Override','TRACE'],['Connection','close'],['Proxy-Custom','p'],['Sec-Custom','s']];
 for(const credentials of['omit','same-origin','include']){
  const r=await send({credentials,referrer:'https://other.test/source',referrerPolicy:'no-referrer',headers:sent});
  const normalized=new Headers(sent),delivered=new Headers();const pairs=Array.isArray(seen.headers)?seen.headers.reduce((a,v,i)=>{if(i%2===0)a.push([v,seen.headers[i+1]]);return a},[]):Object.entries(seen.headers);
  for(const pair of pairs)if(normalized.has(pair[0]))delivered.append(pair[0],pair[1]);
  if(serverEmbedded)verify(JSON.stringify(pairs.filter(pair=>normalized.has(pair[0])))===JSON.stringify([...normalized]),'handler sorted-and-combined order');
  const expected=new Headers(sent);if(!serverEmbedded)expected.delete('host');
  verify(JSON.stringify([...delivered])===JSON.stringify([...expected]),'caller headers reach handler');out('transport '+credentials,[...normalized]);
  out('fetched '+credentials,[r.type,r.url,r.status,r.headers.getSetCookie(),r.headers.get('set-cookie'),r.headers.get('set-cookie2'),await r.text()]);
  let mutation='accepted';try{r.headers.append('set-cookie','no=1')}catch(e){mutation=e.name}out('fetched immutable '+credentials,mutation);
 }
 for(const mode of['cors','same-origin','no-cors']){
  status=200;const normal=await send({mode});out('normal '+mode,[normal.type,normal.url,normal.status,normal.headers.getSetCookie(),await normal.text()]);
  status=302;const r=await send({mode,redirect:'manual'}),copy=r.clone();
  let mutation='accepted';try{copy.headers.delete('set-cookie')}catch(e){mutation=e.name}
  out('manual '+mode,[r.type,r.url,r.status,r.headers.getSetCookie(),await r.text(),copy.headers.getSetCookie(),await copy.text(),mutation]);
 }
 follow=true;{const r=await send({redirect:'follow'});out('follow final',[r.type,r.url,r.status,r.redirected,r.headers.getSetCookie(),await r.text()])}follow=false;
 for(const n of[65536,65537,1048576]){status=200;const r=await send({method:'POST',body:'x'.repeat(n),keepalive:true});out('keepalive '+n,r.status);await r.text()}
 status=302;try{await send({redirect:'error'});out('redirect error','accepted')}catch(e){out('redirect error',e.name)}
 status=200;
 const r=await send({method:'POST',headers:{'content-length':'999'},body:'abc'});
 const deliveredLength=Array.isArray(seen.headers)?seen.headers.reduce((a,v,i)=>{if(i%2===0)a.push([v,seen.headers[i+1]]);return a},[]):Object.entries(seen.headers);
 verify(new Request('https://example.com',{method:'POST',headers:{'content-length':'999'},body:'abc'}).headers.get('content-length')==='999','public content length unchanged');
 verify(new Headers(deliveredLength).get('content-length')===(serverEmbedded?'999':'999, 3'),'documented content length transport difference');await r.text();
 if(serverEmbedded)JAWSM.setFetchHandler(undefined);
 out('explicit content length',true);
})().catch(e=>{console.log('FAIL',e.name,e.message);throw e});
