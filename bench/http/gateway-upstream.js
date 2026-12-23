// Local benchmark fixture, shared by every engine. Deno is not a runtime backend.
var requests = 0, active = 0, maximum = 0, connections = new Set();
Deno.serve({hostname:'127.0.0.1',port:0,onListen:function(a){console.log(JSON.stringify({address:a.hostname+':'+a.port}));}}, async function(request,info) {
  var url=new URL(request.url);
  if(url.pathname==='/__fixture_metrics')return Response.json({requests:requests,active:active,maximum:maximum,connections:connections.size});
  requests++;active++;maximum=Math.max(maximum,active);connections.add(info.remoteAddr.hostname+':'+info.remoteAddr.port);
  try {
    var delay=Math.min(1000,Math.max(0,Number(url.searchParams.get('delay'))||0));
    if(delay)await new Promise(function(resolve){setTimeout(resolve,delay);});
    if(url.searchParams.has('fail')||(url.searchParams.has('retry')&&!url.searchParams.has('attempt')))return Response.json({error:'unavailable'},{status:503});
    var items=url.pathname==='/left' ? [{id:1,name:'one',tags:['a','shared']},{id:2,name:'old',tags:['shared']}] : [{id:2,name:'two',tags:['shared','b']},{id:3,name:'three',tags:['c']}];
    return Response.json({items:items});
  } finally {active--;}
});
