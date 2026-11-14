// Original two-configuration regression; Node exercises the server configuration.
const browserExpected=typeof __fetchBrowserExpected==='undefined'?false:__fetchBrowserExpected;
const requestPolicy=new Request('https://example.com',{mode:'no-cors',headers:{cookie:'a=1','x-private':'x','content-type':'application/json'}});
if((requestPolicy.headers.get('cookie')===null)!==browserExpected)throw Error('request policy');
if((requestPolicy.headers.get('x-private')===null)!==browserExpected)throw Error('no-cors policy');
const responsePolicy=new Response('x',{headers:{'set-cookie':'a=1'}});
if((responsePolicy.headers.get('set-cookie')===null)!==browserExpected)throw Error('response policy');
for(const value of[requestPolicy,requestPolicy.clone(),responsePolicy,responsePolicy.clone()]){
 value.headers.append('set-cookie','b=2');if((value.headers.getSetCookie().length===0)!==browserExpected)throw Error('clone guard');
}
for(const value of[Response.error(),Response.error().clone(),Response.redirect('https://example.com'),Response.redirect('https://example.com').clone()]){
 let caught=false;try{value.headers.append('set-cookie','x=1')}catch(e){caught=e instanceof TypeError}if(!caught)throw Error('immutable guard');
}
console.log('header policy and immutable guards ok');
if(typeof JAWSM!=='undefined'){
 JAWSM.setFetchHandler(async record=>({status:302,headers:['set-cookie','a=1','location','https://example.com/next'],body:new Uint8Array([65,66]),url:record.url}));
 (async function(){const r=await fetch('https://example.com/path#f',{redirect:'manual'}),copy=r.clone();
  if(r.status!==(browserExpected?0:302)||r.type!==(browserExpected?'opaqueredirect':'basic'))throw Error('manual redirect policy');
  if(r.headers.getSetCookie().length!==(browserExpected?0:1)||await r.text()!==(browserExpected?'':'AB'))throw Error('fetch exposure policy');
  let caught=false;try{copy.headers.set('set-cookie','x=1')}catch(e){caught=e instanceof TypeError}if(!caught)throw Error('fetched immutable');
  let quota=false;try{const large=await fetch('https://example.com',{method:'POST',body:'x'.repeat(65537),keepalive:true});await large.text()}catch(e){quota=e instanceof TypeError}if(quota!==browserExpected)throw Error('keepalive policy');
  JAWSM.setFetchHandler(undefined);
 })().catch(e=>{console.log('FAIL',e.name,e.message);throw e});
}
